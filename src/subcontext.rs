//! Subcontexts: parts of the graph that are made anew for every run.

use std::future::Future;
use std::panic::resume_unwind;
use std::sync::{Arc, Weak};

use crate::binding::{Binding, BindingData, BindingKind, MadeErased, Origin, Produced, Provider};
use crate::component::{Erased, KeyMarker, erase, unerase};
use crate::error::{Error, ProvisioningError, ProvisioningFailure, SubcontextError};
use crate::key::DIKey;
use crate::locator::{Locator, LocatorInner};
use crate::module::Module;
use crate::plan::{Plan, StepKind};
use crate::produce::{caught, closed, execute, finish};

/// What the binding of a subcontext adds to an ordinary binding.
#[derive(Clone)]
pub(crate) struct SubcontextDef {
    pub module: Module,
    /// The keys that the caller of a run supplies.
    pub locals: Vec<DIKey>,
    /// The key of what a run produces.
    pub result: DIKey,
    /// Computes what a run produces from components of the run; without it a run produces the
    /// component of `result`.
    pub extract: Option<Provider>,
    /// Where the definition was written, for the errors of the extracting function.
    pub origin: Origin,
    /// Wraps the subcontext of one locator into the component of the binding.
    pub wrap: fn(Arc<SubcontextCore>) -> Erased,
}

impl SubcontextDef {
    /// The keys that a run needs in the end.
    pub fn roots(&self) -> Vec<DIKey> {
        match &self.extract {
            Some(extract) => extract.dependencies(),
            None => vec![self.result.clone()],
        }
    }

    pub fn same_as(&self, other: &SubcontextDef) -> bool {
        let same_extract = match (&self.extract, &other.extract) {
            (Some(a), Some(b)) => a.identity == b.identity && a.params == b.params,
            (None, None) => true,
            _ => false,
        };
        self.result == other.result
            && same_extract
            && self.locals.len() == other.locals.len()
            && self.locals.iter().all(|l| other.locals.contains(l))
            && self.module == other.module
    }

    pub fn describe(&self) -> String {
        let mut out = format!("subcontext of {}", self.result);
        if !self.locals.is_empty() {
            let locals: Vec<String> = self.locals.iter().map(DIKey::to_string).collect();
            out.push_str(&format!(" (local: {})", locals.join(", ")));
        }
        out
    }
}

/// The subcontext of one locator.
pub(crate) struct SubcontextCore {
    pub def: SubcontextDef,
    /// The key of the subcontext.
    pub key: DIKey,
    /// The plan of one run.
    pub plan: Plan,
    /// The locator that holds the subcontext: its runs are children of it.
    pub parent: Weak<LocatorInner>,
}

impl SubcontextCore {
    fn parent(&self) -> Result<Arc<LocatorInner>, SubcontextError> {
        match self.parent.upgrade() {
            Some(parent) if !parent.is_closed() => Ok(parent),
            _ => Err(SubcontextError::Closed {
                subcontext: self.key.clone(),
            }),
        }
    }

    /// Checks what the caller gave against what is declared and what a run needs.
    fn check(&self, locals: &[(DIKey, Erased)]) -> Result<(), SubcontextError> {
        for (i, (key, _)) in locals.iter().enumerate() {
            if !self.def.locals.contains(key) {
                return Err(SubcontextError::NotLocal {
                    subcontext: self.key.clone(),
                    key: key.clone(),
                });
            }
            if locals[..i].iter().any(|(earlier, _)| earlier == key) {
                return Err(SubcontextError::GivenTwice {
                    subcontext: self.key.clone(),
                    key: key.clone(),
                });
            }
        }
        for key in self.plan.of_kind(StepKind::Local) {
            if !locals.iter().any(|(given, _)| *given == key) {
                return Err(SubcontextError::NotGiven {
                    subcontext: self.key.clone(),
                    key,
                });
            }
        }
        Ok(())
    }

    /// The keys that make a run asynchronous: its steps, and the function that extracts.
    fn async_steps(&self) -> Vec<DIKey> {
        let mut keys = self.plan.async_steps();
        if self
            .def
            .extract
            .as_ref()
            .is_some_and(|extract| extract.is_async)
        {
            keys.push(self.def.result.clone());
        }
        keys
    }

    /// Runs the plan of the subcontext into a child locator and returns what a run produces
    /// with it.
    async fn produce(&self, locals: Vec<(DIKey, Erased)>) -> Result<(Erased, Locator), Error> {
        let parent = self.parent()?;
        self.check(&locals)?;
        let child = execute(&self.plan, Some(parent), locals).await?;
        let Some(extract) = &self.def.extract else {
            let result = child.inner().find(&self.def.result).unwrap_or_else(|| {
                panic!(
                    "drist: internal error: the run of {} did not make {}",
                    self.key, self.def.result
                )
            });
            return Ok((result, child));
        };
        let arguments: Vec<Erased> = extract
            .params
            .iter()
            .map(|param| {
                child.inner().find(&param.key).unwrap_or_else(|| {
                    panic!(
                        "drist: internal error: the run of {} did not make {}",
                        self.key, param.key
                    )
                })
            })
            .collect();
        let extracting = caught(async {
            match extract.produce(&arguments) {
                Produced::Ready(made) => made,
                Produced::Pending(future) => future.await,
            }
        });
        let produced = match extracting.await {
            Ok(produced) => produced,
            Err(panic) => {
                let _ = child.inner().close_async().await;
                resume_unwind(panic)
            }
        };
        match produced {
            Ok(MadeErased { value, release }) => {
                // The locator of the run owns what was extracted, like a component: it releases
                // it first and then lets go of it, before the components it was made from.
                child
                    .inner()
                    .held(self.def.result.clone(), Arc::clone(&value));
                if let Some(release) = release {
                    child.inner().acquired(self.def.result.clone(), release);
                }
                Ok((value, child))
            }
            Err(cause) => {
                let cleanup = child.inner().close_async().await;
                Err(Error::Provisioning(ProvisioningError {
                    failure: ProvisioningFailure::Constructor {
                        key: self.def.result.clone(),
                        binding: self.extractor_binding(extract),
                        cause,
                    },
                    cleanup,
                }))
            }
        }
    }

    /// The function that extracts, as the binding that an error names.
    fn extractor_binding(&self, extract: &Provider) -> Binding {
        Binding(Arc::new(BindingData {
            key: self.def.result.clone(),
            kind: BindingKind::Make,
            tags: Vec::new(),
            provider: Some(extract.clone()),
            origin: self.def.origin,
            annotations: Vec::new(),
            defects: Vec::new(),
            sub: None,
            assemble: None,
        }))
    }
}

/// Makes a `T` on demand, any number of times, each time with components of its own.
///
/// It is for what lives shorter than the application: the handling of one request, one job, one
/// session. A subcontext is bound with [`make_subcontext`](crate::make_subcontext) and a module
/// of its own. It is a component like any other, of type `Subcontext<T>`; whoever receives it
/// runs it:
///
/// ```
/// use std::sync::Arc;
/// use drist::{make, make_subcontext, module, Injector, Subcontext};
///
/// struct Request { path: String }
/// struct Orders { table: String }                      // shared by all requests
/// struct Handler { answer: String }                    // made for every request
///
/// fn handler(request: &Request, orders: &Orders) -> Handler {
///     Handler { answer: format!("{} from {}", request.path, orders.table) }
/// }
///
/// struct Server { handlers: Arc<Subcontext<Handler>> }
///
/// impl Server {
///     fn handle(&self, path: &str) -> Result<String, drist::Error> {
///         let request = Request { path: path.to_string() };
///         self.handlers.provide(request).run(|handler| handler.answer.clone())
///     }
/// }
///
/// let per_request = module![make::<Handler>().from(handler)];
/// let app = module![
///     make::<Orders>().from(|| Orders { table: "orders".to_string() }),
///     make_subcontext::<Handler>(per_request).local::<Request>(),
///     make::<Server>().from(|handlers: Arc<Subcontext<Handler>>| Server { handlers }),
/// ];
///
/// let answer = Injector::new().run(&app, (), |server: &Server| server.handle("/orders/7"))??;
/// assert_eq!(answer, "/orders/7 from orders");
/// # Ok::<(), drist::Error>(())
/// ```
///
/// Every run constructs what the `T` needs from the module of the subcontext, with the values
/// the caller provides as local dependencies, calls the function, and releases what it
/// constructed. What the module of the subcontext does not bind comes from the surrounding
/// module: it is constructed once, with the application, and is shared by all runs.
///
/// A subcontext may be run from several threads at once; every run has its own components. A
/// run that is asked for after the locator of the subcontext was closed is refused.
pub struct Subcontext<T: ?Sized> {
    core: Arc<SubcontextCore>,
    _result: KeyMarker<T>,
}

impl<T: ?Sized + Send + Sync + 'static> Subcontext<T> {
    pub(crate) fn wrap(core: Arc<SubcontextCore>) -> Erased {
        erase(Arc::new(Subcontext::<T> {
            core,
            _result: KeyMarker::new(),
        }))
    }

    fn start(&self) -> Run<'_, T> {
        Run {
            subcontext: self,
            locals: Vec::new(),
        }
    }

    /// Starts a run with the local dependency of the unnamed key of `L`; further ones are added
    /// to what this returns, and `run` or `run_async` of it does the run.
    pub fn provide<L: Send + Sync + 'static>(&self, value: L) -> Run<'_, T> {
        self.start().provide(value)
    }

    /// Starts a run with a named local dependency; see [`Subcontext::provide`].
    pub fn provide_named<L: Send + Sync + 'static>(
        &self,
        name: impl Into<Arc<str>>,
        value: L,
    ) -> Run<'_, T> {
        self.start().provide_named(name, value)
    }

    /// Starts a run with a local dependency that exists as a shared handle already, or whose
    /// key is not `Sized`; see [`Subcontext::provide`].
    pub fn provide_shared<L: ?Sized + Send + Sync + 'static>(&self, value: Arc<L>) -> Run<'_, T> {
        self.start().provide_shared(value)
    }

    /// A run without local dependencies; see [`Run::run`].
    pub fn run<R>(&self, function: impl FnOnce(&T) -> R) -> Result<R, Error> {
        self.start().run(function)
    }

    /// An asynchronous run without local dependencies; see [`Run::run_async`].
    pub async fn run_async<Fut: Future>(
        &self,
        function: impl FnOnce(Arc<T>) -> Fut,
    ) -> Result<Fut::Output, Error> {
        self.start().run_async(function).await
    }

    /// The plan of one run.
    pub fn plan(&self) -> &Plan {
        &self.core.plan
    }

    /// Whether a run has to be awaited: its plan has an asynchronous step, or the function
    /// that extracts the result is asynchronous. Such a run is done with `run_async`; `run`
    /// refuses it.
    pub fn is_async(&self) -> bool {
        !self.core.async_steps().is_empty()
    }
}

/// A run of a [`Subcontext`] that is being prepared: the local dependencies given so far.
#[must_use = "a run does nothing until `run` or `run_async` is called"]
pub struct Run<'a, T: ?Sized> {
    subcontext: &'a Subcontext<T>,
    locals: Vec<(DIKey, Erased)>,
}

impl<T: ?Sized + Send + Sync + 'static> Run<'_, T> {
    /// Adds the local dependency of the unnamed key of `L`.
    pub fn provide<L: Send + Sync + 'static>(mut self, value: L) -> Self {
        self.locals.push((DIKey::of::<L>(), erase(Arc::new(value))));
        self
    }

    /// Adds a named local dependency.
    pub fn provide_named<L: Send + Sync + 'static>(
        mut self,
        name: impl Into<Arc<str>>,
        value: L,
    ) -> Self {
        self.locals
            .push((DIKey::named::<L>(name), erase(Arc::new(value))));
        self
    }

    /// Adds a local dependency that exists as a shared handle already, or whose key is not
    /// `Sized`.
    pub fn provide_shared<L: ?Sized + Send + Sync + 'static>(mut self, value: Arc<L>) -> Self {
        self.locals.push((DIKey::of::<L>(), erase(value)));
        self
    }

    /// Adds a named local dependency that exists as a shared handle already.
    pub fn provide_shared_named<L: ?Sized + Send + Sync + 'static>(
        mut self,
        name: impl Into<Arc<str>>,
        value: Arc<L>,
    ) -> Self {
        self.locals.push((DIKey::named::<L>(name), erase(value)));
        self
    }

    /// Constructs a `T`, passes it to the function and releases what was constructed for it.
    ///
    /// Every local dependency that the `T` needs must have been provided; one that is declared
    /// and not needed may be left out, and one that is not declared is refused. Releasing
    /// happens also when the function panics, and the library lets go of the `T` after its
    /// release, as of a component. What the function returns is returned, unless a release
    /// fails.
    ///
    /// A run that has asynchronous steps is refused: it is done with [`Run::run_async`].
    pub fn run<R>(self, function: impl FnOnce(&T) -> R) -> Result<R, Error> {
        let core = &self.subcontext.core;
        let keys = core.async_steps();
        if !keys.is_empty() {
            return Err(SubcontextError::Asynchronous {
                subcontext: core.key.clone(),
                keys,
            }
            .into());
        }
        let (component, child) = finish(core.produce(self.locals))?;
        // The locator of the run holds the component too and is what lets go of it. This handle
        // is declared after the locator, so it goes first on every path, a panic included.
        let shared = Arc::clone(unerase::<T>(&component));
        drop(component);
        let result = function(&shared);
        drop(shared);
        child.close()?;
        Ok(result)
    }

    /// The asynchronous form of [`Run::run`]: the run may have asynchronous steps, and what
    /// the function returns is awaited before the components of the run are released. The
    /// function receives a shared handle, which its future may keep.
    pub async fn run_async<Fut: Future>(
        self,
        function: impl FnOnce(Arc<T>) -> Fut,
    ) -> Result<Fut::Output, Error> {
        let (component, child) = self.subcontext.core.produce(self.locals).await?;
        // the locator of the run holds the component too and is what lets go of it
        let shared = Arc::clone(unerase::<T>(&component));
        drop(component);
        let outcome = caught(async { function(shared).await }).await;
        let released = child.inner().close_async().await;
        match outcome {
            Ok(result) => {
                closed(released)?;
                Ok(result)
            }
            Err(panic) => resume_unwind(panic),
        }
    }
}
