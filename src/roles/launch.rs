//! A launch: steps 1 to 9, in a synchronous and an asynchronous form that share the code.

use std::fmt;
use std::future::Future;
use std::io::Write;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use crate::cli::EntrypointArgs;
use crate::error::Error;
use crate::latch::{Latch, LatchFuture};
use crate::locator::Locator;
use crate::plan::{Plan, StepKind};
use crate::planner::Roots;
use crate::produce::Injector;
use crate::set::Set;

use super::activation::unset_axes;
use super::app::{App, Launch, Sinks, stdout_colors};
use super::bundled::{EntryTag, ServiceEntry, TaskEntry};
use super::call::{
    Stopper, run_task_async, run_task_sync, start_service_async, start_service_sync, stop_async,
    stop_sync,
};
use super::error::{LaunchError, LaunchFailure};
use super::info::{RoleBinding, format_axes};
use super::output::Output;
use super::role::{Runner, ServiceImpl, TaskImpl};
use super::signal::Interrupt;

/// How [`App::run`] and [`App::run_async`] run: where they write, whether they wait for a
/// request to stop, and the request to stop of the caller.
///
/// ```
/// use drist::roles::{Buffer, Interrupt, RunOptions};
///
/// let (out, log) = (Buffer::new(), Buffer::new());
/// let options = RunOptions::new()
///     .output(out.clone())      // what roles print
///     .log(log.clone())         // the log of the launcher
///     .interrupt(Interrupt::new());
/// # let _ = options;
/// ```
#[derive(Default)]
pub struct RunOptions {
    output: Option<Box<dyn Write + Send>>,
    log: Option<Box<dyn Write + Send>>,
    immediate: bool,
    interrupt: Option<Interrupt>,
}

impl RunOptions {
    /// The defaults: roles print to the standard output, with colours when it is a terminal
    /// that shows them; the launcher logs to the standard error; a launch with services waits
    /// for a request to stop; nobody outside can request it.
    pub fn new() -> RunOptions {
        RunOptions::default()
    }

    /// Roles print to `sink`, without colours.
    pub fn output(mut self, sink: impl Write + Send + 'static) -> RunOptions {
        self.output = Some(Box::new(sink));
        self
    }

    /// The launcher logs to `sink`.
    pub fn log(mut self, sink: impl Write + Send + 'static) -> RunOptions {
        self.log = Some(Box::new(sink));
        self
    }

    /// The launcher stops the services as soon as all of them have started, without waiting
    /// for a request to stop. It is for tests of the startup and the shutdown.
    pub fn exit_immediately(mut self) -> RunOptions {
        self.immediate = true;
        self
    }

    /// The request to stop that the caller makes; without it the launch has one that nobody
    /// outside can request.
    pub fn interrupt(mut self, interrupt: Interrupt) -> RunOptions {
        self.interrupt = Some(interrupt);
        self
    }
}

impl fmt::Debug for RunOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunOptions")
            .field("output", &self.output.is_some())
            .field("log", &self.log.is_some())
            .field("exit_immediately", &self.immediate)
            .field("interrupt", &self.interrupt)
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sync,
    Async,
}

/// Runs a future that never waits. In the synchronous mode the launch calls only synchronous
/// code and blocks the thread where it waits, so its future is ready at the first poll.
fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => {
            unreachable!("invariant: a synchronous launch never waits on a future")
        }
    }
}

impl App {
    /// Launches the roles that the command line names; `args` is the command line without the
    /// program name.
    ///
    /// The launch does what [the module documentation](super) describes, in this order: it
    /// parses and checks the command line, builds the activation, plans the roles as the roots
    /// of one plan, constructs the plan, runs the tasks one after another in the order of the
    /// command line, starts the services in that order, waits for a request to stop (an
    /// [`Interrupt`], or the [`ShutdownInitiator`](super::ShutdownInitiator)), stops the
    /// services in the reverse order of their start and releases what was acquired. A launch
    /// without services ends after its tasks.
    ///
    /// It returns `Ok` when all that went well. What was started before a failure is stopped
    /// and released first; [`LaunchError`] lists every failure. A task or a service that panics
    /// is one that failed. A constructor that panics is not caught: the panic continues after
    /// what was acquired is released.
    ///
    /// A launch that names a role declared with [`make_async_task`](super::make_async_task) or
    /// [`make_async_service`](super::make_async_service), that runs one through `:all-tasks`
    /// or `:all-roles`, or whose plan has asynchronous steps, is refused before anything is
    /// constructed ([`LaunchFailure::NeedsAsync`]): it is launched with [`App::run_async`].
    pub fn run<S: AsRef<str>>(&self, args: &[S], options: RunOptions) -> Result<(), LaunchError> {
        let args = args.iter().map(|a| a.as_ref().to_string()).collect();
        finish(launch(self.clone(), args, options, Mode::Sync))
    }

    /// Launches the roles that the command line names, as [`App::run`] does, for any launch:
    /// asynchronous roles, constructors and releases are awaited.
    ///
    /// The future needs no particular runtime: it spawns nothing and uses no timer, and the
    /// request to stop wakes it. It does not borrow its arguments. Synchronous roles, stops,
    /// constructors and releases are called in place and block the thread that polls the
    /// future while they run.
    ///
    /// Dropping the future before it is ready abandons the launch: the stops of the services
    /// that are synchronous still run, in reverse order, and the locator releases what was
    /// acquired as a dropped [`Locator`] does, without the asynchronous releases. Asynchronous
    /// stops do not run, and a role that was being awaited is dropped where it was.
    pub fn run_async<S: AsRef<str>>(
        &self,
        args: &[S],
        options: RunOptions,
    ) -> impl Future<Output = Result<(), LaunchError>> + Send + 'static {
        let args = args.iter().map(|a| a.as_ref().to_string()).collect();
        launch(self.clone(), args, options, Mode::Async)
    }
}

/// The services that run, and what stops them. Dropped before they were stopped, as when the
/// future of a launch is dropped, it stops those whose stops are synchronous.
struct Running {
    services: Vec<(String, Stopper)>,
}

impl Drop for Running {
    fn drop(&mut self) {
        while let Some((_, stopper)) = self.services.pop() {
            if let Stopper::Sync(stop) = stopper {
                // an abandoned launch has nowhere to report a failure
                let _ = stop_sync(stop);
            }
        }
    }
}

fn ids(roles: &[RoleBinding]) -> String {
    let names: Vec<&str> = roles.iter().map(|r| r.descriptor.id()).collect();
    format!("[{}]", names.join(" "))
}

/// The asynchronous roles that a synchronous launch would have to run: those it names, and
/// those of the sets of all roles in its plan.
fn async_roles(launch: &Launch, plan: Option<&Plan>) -> Vec<String> {
    let mut out: Vec<String> = launch
        .info
        .required
        .iter()
        .filter(|r| r.is_async)
        .map(|r| r.descriptor.id().to_string())
        .collect();
    let Some(plan) = plan else {
        return out;
    };
    let sets = plan.steps().iter().filter(|s| {
        s.kind() == StepKind::Set
            && (s.key().is::<Set<TaskEntry>>() || s.key().is::<Set<ServiceEntry>>())
    });
    for step in sets {
        for element in step.elements() {
            let entry = element
                .annotation::<EntryTag>()
                .filter(|e| e.is_async && !out.contains(&e.role));
            if let Some(entry) = entry {
                out.push(entry.role.clone());
            }
        }
    }
    out
}

async fn launch(
    app: App,
    args: Vec<String>,
    options: RunOptions,
    mode: Mode,
) -> Result<(), LaunchError> {
    let RunOptions {
        output,
        log,
        immediate,
        interrupt,
    } = options;
    let output = match output {
        Some(sink) => Output::new(sink, false),
        None => Output::new(std::io::stdout(), stdout_colors()),
    };
    let log_sink = log.unwrap_or_else(|| Box::new(std::io::stderr()));
    let sinks = Sinks {
        output,
        log: log_sink,
    };
    let launch = app.prepare(&args, sinks, interrupt.unwrap_or_default())?;
    let log = launch.logger.clone();
    log.info(
        "Application is about to start",
        &[("name", &app.name), ("version", &app.version)],
    );
    log.info(
        "Roles",
        &[
            ("launching", &ids(&launch.info.required)),
            ("available", &ids(&launch.info.available)),
        ],
    );
    let unset = unset_axes(&launch.module.axes(), &launch.activation);
    if !unset.is_empty() {
        log.warn(
            "Some axes have no choice, neither on the command line nor by default",
            &[("axes", &format_axes(&unset))],
        );
    }
    if mode == Mode::Sync {
        let roles = async_roles(&launch, None);
        if !roles.is_empty() {
            return Err(LaunchError::of(LaunchFailure::NeedsAsync {
                roles,
                keys: Vec::new(),
            }));
        }
    }

    let injector = Injector::new();
    let plan = injector
        .plan(
            &launch.module,
            launch.activation.clone(),
            Roots::keys_of(launch.roots.clone()),
        )
        .map_err(|e| LaunchError::of(LaunchFailure::Library(e)))?;
    if mode == Mode::Sync {
        let roles = async_roles(&launch, Some(&plan));
        let keys = plan.async_steps();
        if !roles.is_empty() || !keys.is_empty() {
            return Err(LaunchError::of(LaunchFailure::NeedsAsync { roles, keys }));
        }
    }
    log.info(
        "Planning finished",
        &[
            ("activation", &launch.activation),
            ("steps", &plan.steps().len()),
        ],
    );
    log.debug("Plan", &[("plan", &plan)]);

    if launch.interrupt.is_requested() {
        return Err(LaunchError::of(
            LaunchFailure::InterruptedBeforeConstruction,
        ));
    }
    let produced = match mode {
        Mode::Sync => injector.produce(&plan),
        Mode::Async => injector.produce_async(&plan).await,
    };
    let locator =
        produced.map_err(|e| LaunchError::of(LaunchFailure::Library(Error::Provisioning(e))))?;

    let mut failures = Vec::new();
    run_roles(&launch, &locator, mode, immediate, &mut failures).await;

    let closed = match mode {
        Mode::Sync => locator.close(),
        Mode::Async => locator.close_async().await,
    };
    if let Err(errors) = closed {
        failures.push(LaunchFailure::Library(Error::Release(errors)));
    }
    log.info("Application finished", &[]);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(LaunchError { failures })
    }
}

struct Entrypoint<'a, R> {
    id: &'a str,
    args: &'a EntrypointArgs,
    role: R,
}

/// Steps 5 to 8: the tasks, the services, the wait, and the stop of the services.
async fn run_roles(
    launch: &Launch,
    locator: &Locator,
    mode: Mode,
    immediate: bool,
    failures: &mut Vec<LaunchFailure>,
) {
    let log = &launch.logger;
    let mut tasks = Vec::new();
    let mut services = Vec::new();
    for ((role, runner), given) in launch
        .info
        .required
        .iter()
        .zip(&launch.runners)
        .zip(&launch.args.roles)
    {
        let component = match locator.lookup(&role.key) {
            Ok(component) => component,
            Err(error) => {
                failures.push(LaunchFailure::Library(Error::Lookup(error)));
                return;
            }
        };
        let (id, args) = (role.descriptor.id(), &given.role_parameters);
        match runner {
            Runner::Task { handle, .. } => tasks.push(Entrypoint {
                id,
                args,
                role: handle(&component),
            }),
            Runner::Service { handle, .. } => services.push(Entrypoint {
                id,
                args,
                role: handle(&component),
            }),
        }
    }

    log.info("Going to run tasks", &[("tasks", &tasks.len())]);
    for task in &tasks {
        if launch.interrupt.is_requested() {
            failures.push(LaunchFailure::Interrupted {
                role: task.id.to_string(),
            });
            return;
        }
        log.info("Task is about to start", &[("task", &task.id)]);
        if let Err(cause) = run_task(&task.role, task.args, mode).await {
            failures.push(LaunchFailure::TaskFailed {
                role: task.id.to_string(),
                cause,
            });
            return;
        }
        log.info("Task finished", &[("task", &task.id)]);
    }
    if services.is_empty() {
        log.info("No services to run, exiting...", &[]);
        if let Some(cause) = launch.shutdown.take_cause() {
            failures.push(LaunchFailure::Shutdown { cause });
        }
        return;
    }

    log.info("Going to run services", &[("services", &services.len())]);
    let mut running = Running {
        services: Vec::new(),
    };
    let mut failure = None;
    for service in &services {
        if launch.interrupt.is_requested() {
            // asked to stop while starting: stop what runs
            break;
        }
        log.info("Role is about to initialize", &[("role", &service.id)]);
        match start_service(&service.role, service.args, mode).await {
            Ok(stopper) => {
                if let Some(stopper) = stopper {
                    running.services.push((service.id.to_string(), stopper));
                }
                log.info("Role initialized", &[("role", &service.id)]);
            }
            Err(cause) => {
                failure = Some(LaunchFailure::ServiceStartFailed {
                    role: service.id.to_string(),
                    cause,
                });
                break;
            }
        }
    }
    if failure.is_none() && !immediate {
        log.info("Waiting for termination...", &[]);
        let woken = Latch::new();
        launch.interrupt.latch().forward_to(&woken);
        launch.shutdown.latch().forward_to(&woken);
        match mode {
            Mode::Sync => woken.wait(),
            Mode::Async => LatchFuture::new(Arc::clone(&woken)).await,
        }
        if launch.interrupt.is_requested() {
            log.warn("Termination requested", &[]);
        } else {
            log.info("Shutdown initiated by the application", &[]);
        }
    }
    log.info("Going to shut down...", &[]);
    failures.extend(failure);
    if let Some(cause) = launch.shutdown.take_cause() {
        failures.push(LaunchFailure::Shutdown { cause });
    }
    while let Some((id, stopper)) = running.services.pop() {
        let stopped = match stopper {
            Stopper::Sync(stop) => stop_sync(stop),
            Stopper::Async(_) if mode == Mode::Sync => {
                unreachable!("invariant: a synchronous launch starts no asynchronous service")
            }
            stopper => stop_async(stopper).await,
        };
        match stopped {
            Ok(()) => log.info("Role stopped", &[("role", &id)]),
            Err(cause) => {
                log.error("Role failed to stop", &[("role", &id), ("error", &cause)]);
                failures.push(LaunchFailure::ServiceStopFailed { role: id, cause });
            }
        }
    }
}

async fn run_task(
    task: &TaskImpl,
    args: &EntrypointArgs,
    mode: Mode,
) -> Result<(), crate::component::BoxError> {
    match mode {
        Mode::Sync => run_task_sync(task, args),
        Mode::Async => run_task_async(task, args).await,
    }
}

async fn start_service(
    service: &ServiceImpl,
    args: &EntrypointArgs,
    mode: Mode,
) -> Result<Option<Stopper>, crate::component::BoxError> {
    match mode {
        Mode::Sync => Ok(start_service_sync(service, args)?.map(Stopper::Sync)),
        Mode::Async => start_service_async(service, args).await,
    }
}
