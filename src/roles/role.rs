//! Roles: the traits a role implements, its descriptor, and the declarations that make a binding
//! a role.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::cli::{EntrypointArgs, ParserDef, RoleParserSchema};
use crate::component::{BoxError, Erased, ReleaseResult, unerase};
use crate::dsl::{Make, make};
use crate::functoid::Functoid;
use crate::key::DIKey;

/// A future of a role, boxed so that roles of different types can be held together.
pub(crate) type RoleFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A role that does its work and ends: a migration, a report.
///
/// It is declared with [`make_task`] and launched by [`App::run`](super::App::run) or
/// [`App::run_async`](super::App::run_async).
pub trait Task: Send + Sync + 'static {
    /// Runs the task with the arguments that followed its name on the command line. The launcher
    /// goes on when it returns; an error, or a panic, ends the application.
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError>;
}

/// A role that keeps running until the application is stopped: a server, a consumer.
///
/// It is declared with [`make_service`].
pub trait Service: Send + Sync + 'static {
    /// Starts the service with the arguments that followed its name on the command line.
    ///
    /// Returns once the service runs; what takes long belongs in a thread. The returned [`Stop`]
    /// is called when the application stops, in the reverse order of the starts, whatever ends
    /// it: a request from outside, the [`ShutdownInitiator`](super::ShutdownInitiator), the
    /// failure of another role or [`RunOptions::exit_immediately`](super::RunOptions::exit_immediately).
    /// The service ends its threads in it. The [`Interrupt`](super::Interrupt) component only
    /// tells that a stop was requested from outside; it is not requested in the other cases.
    fn start(&self, args: &EntrypointArgs) -> Result<Stop, BoxError>;
}

/// The asynchronous form of [`Task`], declared with [`make_async_task`] and launched only by
/// [`App::run_async`](super::App::run_async). An implementation may be an `async fn`:
///
/// ```
/// use drist::BoxError;
/// use drist::cli::EntrypointArgs;
/// use drist::roles::AsyncTask;
///
/// struct Report;
///
/// impl AsyncTask for Report {
///     async fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
///         println!("report for {:?}", args.free_args);
///         Ok(())
///     }
/// }
/// ```
pub trait AsyncTask: Send + Sync + 'static {
    /// Runs the task; see [`Task::run`].
    fn run(&self, args: &EntrypointArgs) -> impl Future<Output = Result<(), BoxError>> + Send;
}

/// The asynchronous form of [`Service`], declared with [`make_async_service`] and launched only
/// by [`App::run_async`](super::App::run_async). An implementation may be an `async fn`.
pub trait AsyncService: Send + Sync + 'static {
    /// Starts the service and returns once it runs; see [`Service::start`]. What keeps running
    /// belongs in a task of the runtime of the application or in a thread, and the returned
    /// [`AsyncStop`] ends it.
    fn start(
        &self,
        args: &EntrypointArgs,
    ) -> impl Future<Output = Result<AsyncStop, BoxError>> + Send;
}

type StopFn = Box<dyn FnOnce() -> Result<(), BoxError> + Send>;
type AsyncStopFn = Box<dyn FnOnce() -> RoleFuture<'static, Result<(), BoxError>> + Send>;

/// What stops a started [`Service`]: a function that runs once, or nothing.
///
/// The launcher calls it when the application stops. Dropping a `Stop` does not call it.
pub struct Stop(Option<StopFn>);

impl Stop {
    /// Nothing to stop: the service ends with the application by itself.
    pub fn none() -> Stop {
        Stop(None)
    }

    /// Stops the service with `stop`, which returns `()` or a `Result` whose error is the failure
    /// of the stop.
    pub fn new<F, R>(stop: F) -> Stop
    where
        F: FnOnce() -> R + Send + 'static,
        R: ReleaseResult,
    {
        Stop(Some(Box::new(move || stop().into_result())))
    }

    pub(crate) fn into_inner(self) -> Option<StopFn> {
        self.0
    }
}

impl fmt::Debug for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() {
            "Stop(..)"
        } else {
            "Stop::none()"
        })
    }
}

/// What stops a started [`AsyncService`]: an asynchronous function that runs once, or nothing.
///
/// The launcher awaits it when the application stops. Dropping an `AsyncStop` does not call it.
pub struct AsyncStop(Option<AsyncStopFn>);

impl AsyncStop {
    /// Nothing to stop.
    pub fn none() -> AsyncStop {
        AsyncStop(None)
    }

    /// Stops the service with the future that `stop` returns; its output is `()` or a `Result`
    /// whose error is the failure of the stop.
    pub fn new<F, Fut, R>(stop: F) -> AsyncStop
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = R> + Send + 'static,
        R: ReleaseResult,
    {
        AsyncStop(Some(Box::new(move || {
            let future = stop();
            Box::pin(async move { future.await.into_result() })
        })))
    }

    pub(crate) fn into_inner(self) -> Option<AsyncStopFn> {
        self.0
    }
}

impl fmt::Debug for AsyncStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() {
            "AsyncStop(..)"
        } else {
            "AsyncStop::none()"
        })
    }
}

/// Names a role and describes its command line.
///
/// ```
/// use drist::cli::ParserDef;
/// use drist::roles::Descriptor;
///
/// let mut options = ParserDef::new();
/// let listen = options.arg("listen", "l", "the address to listen on", "<host:port>");
/// let api = Descriptor::new("api").doc("serve the API").options(&options);
/// assert_eq!(api.id(), "api");
/// # let _ = listen;
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    id: String,
    doc: String,
    notes: String,
    options: ParserDef,
    free_args: bool,
}

impl Descriptor {
    /// A role launched as `:id`, without documentation, options or free arguments.
    pub fn new(id: impl Into<String>) -> Descriptor {
        Descriptor {
            id: id.into(),
            doc: String::new(),
            notes: String::new(),
            options: ParserDef::new(),
            free_args: false,
        }
    }

    /// The descriptor with a text that describes the role in the help.
    pub fn doc(mut self, text: impl Into<String>) -> Descriptor {
        self.doc = text.into();
        self
    }

    /// The descriptor with a text that follows the options of the role in the help.
    pub fn notes(mut self, text: impl Into<String>) -> Descriptor {
        self.notes = text.into();
        self
    }

    /// The descriptor with the options the role accepts.
    pub fn options(mut self, options: &ParserDef) -> Descriptor {
        self.options = options.clone();
        self
    }

    /// The descriptor of a role that accepts free arguments.
    pub fn free_args(mut self) -> Descriptor {
        self.free_args = true;
        self
    }

    /// The name of the role on the command line, without the colon.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The text that describes the role in the help; may be empty.
    pub fn doc_text(&self) -> &str {
        &self.doc
    }

    /// The text that follows the options in the help; may be empty.
    pub fn notes_text(&self) -> &str {
        &self.notes
    }

    /// The options the role accepts.
    pub fn option_defs(&self) -> &ParserDef {
        &self.options
    }

    /// Whether the role accepts free arguments.
    pub fn free_args_allowed(&self) -> bool {
        self.free_args
    }

    /// The description of the role for the help.
    pub(crate) fn schema(&self) -> RoleParserSchema {
        RoleParserSchema {
            id: self.id.clone(),
            parser: self.options.clone(),
            doc: self.doc.clone(),
            notes: self.notes.clone(),
            free_args_allowed: self.free_args,
        }
    }
}

/// Tells a task from a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoleKind {
    /// A [`Task`] or an [`AsyncTask`].
    Task,
    /// A [`Service`] or an [`AsyncService`].
    Service,
}

impl fmt::Display for RoleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RoleKind::Task => "task",
            RoleKind::Service => "service",
        })
    }
}

// ---- how the launcher runs a role ----

pub(crate) trait DynAsyncTask: Send + Sync {
    fn run_boxed<'a>(&'a self, args: &'a EntrypointArgs) -> RoleFuture<'a, Result<(), BoxError>>;
}

impl<T: AsyncTask> DynAsyncTask for T {
    fn run_boxed<'a>(&'a self, args: &'a EntrypointArgs) -> RoleFuture<'a, Result<(), BoxError>> {
        Box::pin(AsyncTask::run(self, args))
    }
}

pub(crate) trait DynAsyncService: Send + Sync {
    fn start_boxed<'a>(
        &'a self,
        args: &'a EntrypointArgs,
    ) -> RoleFuture<'a, Result<AsyncStop, BoxError>>;
}

impl<T: AsyncService> DynAsyncService for T {
    fn start_boxed<'a>(
        &'a self,
        args: &'a EntrypointArgs,
    ) -> RoleFuture<'a, Result<AsyncStop, BoxError>> {
        Box::pin(AsyncService::start(self, args))
    }
}

/// A task that runs in both launches, in the form that suits each: the bundled roles.
pub(crate) trait DualTask: Send + Sync + 'static {
    fn run_sync(&self, args: &EntrypointArgs) -> Result<(), BoxError>;
    fn run_async<'a>(&'a self, args: &'a EntrypointArgs) -> RoleFuture<'a, Result<(), BoxError>>;
}

/// A service that runs in both launches; see [`DualTask`].
pub(crate) trait DualService: Send + Sync + 'static {
    fn start_sync(&self, args: &EntrypointArgs) -> Result<Stop, BoxError>;
    fn start_async<'a>(
        &'a self,
        args: &'a EntrypointArgs,
    ) -> RoleFuture<'a, Result<AsyncStop, BoxError>>;
}

/// The component of a task, in the form the launcher calls.
#[derive(Clone)]
pub(crate) enum TaskImpl {
    Sync(Arc<dyn Task>),
    Async(Arc<dyn DynAsyncTask>),
    Dual(Arc<dyn DualTask>),
}

/// The component of a service, in the form the launcher calls.
#[derive(Clone)]
pub(crate) enum ServiceImpl {
    Sync(Arc<dyn Service>),
    Async(Arc<dyn DynAsyncService>),
    Dual(Arc<dyn DualService>),
}

/// How the launcher turns the component of a role into something it can call: from the
/// component in a locator, and as the element of the set of all roles that `:all-tasks` and
/// `:all-roles` run, which depends on the key of the role.
#[derive(Clone, Copy)]
pub(crate) enum Runner {
    Task {
        handle: fn(&Erased) -> TaskImpl,
        element: fn(&DIKey) -> Functoid<TaskImpl>,
    },
    Service {
        handle: fn(&Erased) -> ServiceImpl,
        element: fn(&DIKey) -> Functoid<ServiceImpl>,
    },
}

impl Runner {
    pub fn kind(&self) -> RoleKind {
        match self {
            Runner::Task { .. } => RoleKind::Task,
            Runner::Service { .. } => RoleKind::Service,
        }
    }
}

/// The annotation that makes a binding a role.
#[derive(Clone)]
pub(crate) struct RoleTag {
    pub descriptor: Descriptor,
    pub runner: Runner,
    pub is_async: bool,
    pub bundled: bool,
}

impl PartialEq for RoleTag {
    // the runner follows from the type of the key, which the binding compares
    fn eq(&self, other: &RoleTag) -> bool {
        self.descriptor == other.descriptor
            && self.runner.kind() == other.runner.kind()
            && self.is_async == other.is_async
            && self.bundled == other.bundled
    }
}

/// The functoid that hands the component of a role, under its key, to the launcher.
fn element<T: Send + Sync + 'static, X: 'static>(
    key: &DIKey,
    wrap: fn(Arc<T>) -> X,
) -> Functoid<X> {
    let functoid = Functoid::<Arc<T>>::identity().map(wrap);
    match key.name() {
        Some(name) => functoid.annotate_arg(0, name),
        None => functoid,
    }
}

#[track_caller]
fn role<T: Send + Sync + 'static>(tag: RoleTag) -> Make<T> {
    make::<T>().annotated(tag)
}

/// Starts the binding of a task: a component of type `T` that is launched as `:id` of the
/// descriptor. The result is an ordinary definition, completed with `from`, `from_value`,
/// `named`, `tagged` and the rest:
///
/// ```
/// use drist::BoxError;
/// use drist::cli::EntrypointArgs;
/// use drist::module;
/// use drist::roles::{Descriptor, Task, make_task};
///
/// struct Migrate;
/// impl Task for Migrate {
///     fn run(&self, _: &EntrypointArgs) -> Result<(), BoxError> { Ok(()) }
/// }
///
/// let roles = module![make_task::<Migrate>(Descriptor::new("migrate")).from(|| Migrate)];
/// # let _ = roles;
/// ```
///
/// A role may be bound several times under different conditions, with `tagged`; the activation
/// selects the binding that a launch constructs and runs. Every declaration of one role, the
/// same name and key, must agree in its descriptor, its kind and whether it is asynchronous:
/// declarations that disagree are refused by every launch and by
/// [`App::check`](super::App::check)
/// ([`DeclarationError::RoleDeclarationsDisagree`](super::DeclarationError::RoleDeclarationsDisagree)).
/// So whether a role is asynchronous does not depend on the activation. Whether its plan has
/// asynchronous steps can: the components that one activation selects may have asynchronous
/// constructors or releases where those of another have none, and then only under that
/// activation a launch needs [`App::run_async`](super::App::run_async).
///
/// The binding is defined where `make_task` is called.
#[track_caller]
pub fn make_task<T: Task>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Task {
            handle: |component| TaskImpl::Sync(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |task| TaskImpl::Sync(task)),
        },
        is_async: false,
        bundled: false,
    })
}

/// Starts the binding of a service; see [`make_task`].
#[track_caller]
pub fn make_service<T: Service>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Service {
            handle: |component| ServiceImpl::Sync(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |service| ServiceImpl::Sync(service)),
        },
        is_async: false,
        bundled: false,
    })
}

/// Starts the binding of an asynchronous task; see [`make_task`]. A launch that names it needs
/// [`App::run_async`](super::App::run_async).
#[track_caller]
pub fn make_async_task<T: AsyncTask>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Task {
            handle: |component| TaskImpl::Async(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |task| TaskImpl::Async(task)),
        },
        is_async: true,
        bundled: false,
    })
}

/// Starts the binding of an asynchronous service; see [`make_task`]. A launch that names it
/// needs [`App::run_async`](super::App::run_async).
#[track_caller]
pub fn make_async_service<T: AsyncService>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Service {
            handle: |component| ServiceImpl::Async(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |service| ServiceImpl::Async(service)),
        },
        is_async: true,
        bundled: false,
    })
}

/// A bundled task that is a plain [`Task`].
#[track_caller]
pub(crate) fn make_bundled_task<T: Task>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Task {
            handle: |component| TaskImpl::Sync(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |task| TaskImpl::Sync(task)),
        },
        is_async: false,
        bundled: true,
    })
}

/// A bundled task that runs in both launches.
#[track_caller]
pub(crate) fn make_dual_task<T: DualTask>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Task {
            handle: |component| TaskImpl::Dual(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |task| TaskImpl::Dual(task)),
        },
        is_async: false,
        bundled: true,
    })
}

/// A bundled service that runs in both launches.
#[track_caller]
pub(crate) fn make_dual_service<T: DualService>(descriptor: Descriptor) -> Make<T> {
    role(RoleTag {
        descriptor,
        runner: Runner::Service {
            handle: |component| ServiceImpl::Dual(Arc::<T>::clone(unerase::<T>(component))),
            element: |key| element::<T, _>(key, |service| ServiceImpl::Dual(service)),
        },
        is_async: false,
        bundled: true,
    })
}
