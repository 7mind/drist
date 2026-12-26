//! The injector, and the execution of plans.

use std::any::Any;
use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use crate::axis::Activation;
use crate::binding::{Binding, MadeErased, Produced};
use crate::component::Erased;
use crate::error::{
    DefinitionError, DefinitionErrors, Error, ProvisioningError, ProvisioningFailure, ReleaseErrors,
};
use crate::functoid::{Args, Inject, ParamInfo, unique_keys};
use crate::key::DIKey;
use crate::locator::{Locator, LocatorInner};
use crate::module::Module;
use crate::plan::{Plan, Step, StepKind};
use crate::planner::{self, Roots};
use crate::subcontext::SubcontextCore;
use crate::verify::{Report, Verify};

/// Runs a future that never waits to its end.
///
/// Whether a plan has asynchronous steps is known before it is executed, and a plan without
/// them is executed by the same code as one with them: its future is ready at the first poll.
pub(crate) fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => {
            panic!("drist: internal error: a plan without asynchronous steps had to wait")
        }
    }
}

/// Awaits a future so that its panic is returned instead of unwinding. The caller releases what
/// was acquired, awaiting the asynchronous releases, and lets the panic continue with
/// [`resume_unwind`].
pub(crate) async fn caught<F: Future>(future: F) -> Result<F::Output, Box<dyn Any + Send>> {
    let mut future = pin!(future);
    poll_fn(
        |context| match catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(context))) {
            Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(panic) => Poll::Ready(Err(panic)),
        },
    )
    .await
}

/// Resolves the arguments of a call: the component of every parameter, in order. `so_far` is
/// the component that a modification receives under the key of its step.
fn arguments(
    locator: &LocatorInner,
    params: &[ParamInfo],
    so_far: Option<(&DIKey, &Erased)>,
) -> Result<Vec<Erased>, DIKey> {
    params
        .iter()
        .map(|param| match so_far {
            Some((key, component)) if param.key == *key => Ok(Arc::clone(component)),
            _ => locator.find(&param.key).ok_or_else(|| param.key.clone()),
        })
        .collect()
}

/// Runs the constructor of a binding. What it acquired is recorded at once, so that a failure
/// of anything that follows releases it.
async fn call(
    locator: &LocatorInner,
    key: &DIKey,
    binding: &Binding,
    so_far: Option<&Erased>,
) -> Result<Erased, ProvisioningError> {
    let provider = binding
        .provider()
        .expect("invariant: a selected binding has a provider");
    let arguments = arguments(
        locator,
        &provider.params,
        so_far.map(|component| (key, component)),
    )
    .unwrap_or_else(|missing| {
        panic!("drist: internal error: the plan runs {key} before {missing}, which it needs")
    });
    let produced = match provider.produce(&arguments) {
        Produced::Ready(made) => made,
        Produced::Pending(future) => future.await,
    };
    match produced {
        Ok(MadeErased { value, release }) => {
            if let Some(release) = release {
                locator.acquired(key.clone(), release);
            }
            Ok(value)
        }
        Err(cause) => Err(ProvisioningError::of(ProvisioningFailure::Constructor {
            key: key.clone(),
            binding: binding.clone(),
            cause,
        })),
    }
}

async fn run_step(locator: &Arc<LocatorInner>, step: &Step) -> Result<(), ProvisioningError> {
    let mark = locator.mark();
    let component = match step.kind {
        StepKind::Import | StepKind::Local => return Ok(()),
        StepKind::Set => {
            let mut elements = Vec::with_capacity(step.elements.len());
            for element in &step.elements {
                elements.push(call(locator, &step.key, element, None).await?);
            }
            let assemble = step
                .declaration
                .as_ref()
                .and_then(|declaration| declaration.0.assemble)
                .expect("invariant: every binding of a set key assembles the set");
            assemble(&elements)
        }
        StepKind::Make => {
            let binding = step
                .binding
                .as_ref()
                .expect("invariant: a step that makes has a binding");
            let mut component = match (&binding.0.sub, &step.subplan) {
                // a subcontext of this locator: its runs are children of it
                (Some(def), Some(subplan)) => (def.wrap)(Arc::new(SubcontextCore {
                    def: def.clone(),
                    key: step.key.clone(),
                    plan: subplan.clone(),
                    parent: Arc::downgrade(locator),
                })),
                _ => call(locator, &step.key, binding, None).await?,
            };
            for modification in &step.modifications {
                // a modification receives the component as it is so far under the key of the step
                component = call(locator, &step.key, modification, Some(&component)).await?;
            }
            component
        }
    };
    locator.made(step.key.clone(), component, mark);
    Ok(())
}

/// Runs the steps of a plan into a new locator. `preset` are components that exist before the
/// first step.
pub(crate) async fn execute(
    plan: &Plan,
    parent: Option<Arc<LocatorInner>>,
    preset: Vec<(DIKey, Erased)>,
) -> Result<Locator, ProvisioningError> {
    if parent.as_ref().is_some_and(|parent| parent.is_closed()) {
        return Err(ProvisioningError::of(ProvisioningFailure::ParentClosed));
    }
    // a local dependency is given by the caller of a run, never taken from a parent
    for key in plan.of_kind(StepKind::Local) {
        if !preset.iter().any(|(given, _)| *given == key) {
            return Err(ProvisioningError::of(ProvisioningFailure::LocalNotGiven {
                key,
            }));
        }
    }
    // If the caller stops polling, dropping the locator releases what was acquired.
    let locator = Locator::new(Arc::new(LocatorInner::new(parent, plan.clone(), preset)));
    // before anything is acquired
    for key in plan.imports() {
        if locator.inner().find(&key).is_none() {
            return Err(ProvisioningError::of(ProvisioningFailure::MissingImport {
                key,
            }));
        }
    }
    for step in plan.steps() {
        match caught(run_step(locator.inner(), step)).await {
            Ok(Ok(())) => {}
            Ok(Err(mut error)) => {
                error.cleanup = locator.inner().close_async().await;
                return Err(error);
            }
            Err(panic) => {
                // The releases run before the panic continues; what they report has nowhere to
                // go.
                let _ = locator.inner().close_async().await;
                resume_unwind(panic);
            }
        }
    }
    Ok(locator)
}

fn refuse_asynchronous(plan: &Plan) -> Result<(), ProvisioningError> {
    let keys = plan.async_steps();
    if keys.is_empty() {
        Ok(())
    } else {
        Err(ProvisioningError::of(ProvisioningFailure::Asynchronous {
            keys,
        }))
    }
}

/// Makes plans from modules, executes them and verifies modules.
///
/// An injector is an immutable value and may be used from several threads at once.
///
/// ```
/// use drist::{make, module, Injector, Roots};
///
/// struct Config { name: String }
/// struct Greeter { greeting: String }
///
/// let app = module![
///     make::<Config>().from(|| Config { name: "world".to_string() }),
///     make::<Greeter>().from(|config: &Config| Greeter { greeting: format!("hello, {}", config.name) }),
/// ];
///
/// let injector = Injector::new();
/// let plan = injector.plan(&app, (), Roots::of::<Greeter>())?;
/// let locator = injector.produce(&plan)?;
/// assert_eq!(locator.get::<Greeter>()?.greeting, "hello, world");
/// locator.close()?;
///
/// // or all of it at once
/// let length = injector.run(&app, (), |greeter: &Greeter| greeter.greeting.len())?;
/// assert_eq!(length, 12);
/// # Ok::<(), drist::Error>(())
/// ```
#[derive(Clone, Default)]
pub struct Injector {
    parent: Option<Arc<LocatorInner>>,
}

impl Injector {
    /// An injector without a parent locator.
    pub fn new() -> Injector {
        Injector::default()
    }

    /// An injector that makes the components of a locator available to everything it plans and
    /// produces: a key that the module does not bind is taken from the parent, and a key that
    /// neither has is a planning error. The locators it produces are children of the parent and
    /// must be closed before it.
    pub fn inherit(parent: &Locator) -> Injector {
        Injector {
            parent: Some(Arc::clone(parent.inner())),
        }
    }

    /// Whether the surroundings of the injector provide a key.
    pub(crate) fn provides(&self, key: &DIKey) -> bool {
        self.parent
            .as_ref()
            .is_some_and(|parent| parent.find(key).is_some())
    }

    /// Decides which bindings of the module construct the roots under the activation, and in
    /// which order. It runs no constructor: a plan is computed from the declared dependencies
    /// alone.
    ///
    /// Only what the roots need takes part. A binding that nothing reaches is not part of the
    /// plan and cannot make planning fail, with one exception: mistakes in definitions, which
    /// [`Module::validate`] reports, are returned for the whole module.
    ///
    /// The activation may leave axes open. Planning then succeeds as long as no decision
    /// depends on an open axis.
    ///
    /// The error is [`Error::Definition`], or an [`Error::Planning`] that lists every defect
    /// found, each with the path from a root to the key at fault.
    pub fn plan(
        &self,
        module: &Module,
        activation: impl Into<Activation>,
        roots: impl Into<Roots>,
    ) -> Result<Plan, Error> {
        let roots: Roots = roots.into();
        planner::plan(module, &activation.into(), roots.keys(), &|key| {
            self.provides(key)
        })
    }

    /// Executes a plan: it runs the constructor of every step in order and returns a locator
    /// with the components. Every call makes its own components; the plan can be produced
    /// again.
    ///
    /// The steps run one after another on the calling thread. When a constructor fails,
    /// everything that was acquired is released, in the reverse order of acquisition, and a
    /// [`ProvisioningError`] is returned. A constructor that panics has the same effect, and
    /// the panic continues.
    ///
    /// A plan with asynchronous steps ([`Plan::is_async`]) is refused before anything runs; it
    /// is executed with [`Injector::produce_async`]. The keys the plan imports must be in the
    /// parent locator of the injector. A plan with local dependencies, such as the plan of a
    /// run of a subcontext ([`Step::subplan`](crate::Step::subplan)), is refused before
    /// anything runs: only a run of the subcontext gives its local dependencies.
    pub fn produce(&self, plan: &Plan) -> Result<Locator, ProvisioningError> {
        refuse_asynchronous(plan)?;
        finish(execute(plan, self.parent.clone(), Vec::new()))
    }

    /// Executes a plan that may have asynchronous steps; see [`Injector::produce`].
    ///
    /// The steps run one after another. The future needs no particular runtime. A failure and
    /// a panic of a constructor release what was acquired, awaiting the asynchronous releases.
    /// When the future is dropped before it is ready, what was acquired so far is released as
    /// by dropping a locator: asynchronous releases do not run.
    pub async fn produce_async(&self, plan: &Plan) -> Result<Locator, ProvisioningError> {
        execute(plan, self.parent.clone(), Vec::new()).await
    }

    fn plan_for<F: Inject<R, P>, R, P>(
        &self,
        module: &Module,
        activation: impl Into<Activation>,
        function: &F,
    ) -> Result<(Plan, Vec<ParamInfo>), Error> {
        let activation: Activation = activation.into();
        let defects = function.defects();
        if !defects.is_empty() {
            // the mistakes of the module first, as planning would report them
            let mut errors = match planner::validated_space(module, &[activation.choices()]) {
                Ok(_) => Vec::new(),
                Err(DefinitionErrors(errors)) => errors,
            };
            errors.extend(defects.into_iter().map(|message| DefinitionError {
                key: None,
                origin: None,
                message,
            }));
            return Err(Error::Definition(DefinitionErrors(errors)));
        }
        let params = function.params();
        let roots = Roots::keys_of(unique_keys(params.iter().map(|p| p.key.clone())));
        Ok((self.plan(module, activation, roots)?, params))
    }

    /// Makes a plan whose roots are the parameters of `function`, produces it, calls the
    /// function with the components and closes the locator:
    ///
    /// ```
    /// # use drist::{make, module, Injector};
    /// # struct Server; impl Server { fn serve(&self) -> u16 { 8080 } }
    /// # let app = module![make::<Server>().from(|| Server)];
    /// let port = Injector::new().run(&app, (), |server: &Server| server.serve())?;
    /// # assert_eq!(port, 8080);
    /// # Ok::<(), drist::Error>(())
    /// ```
    ///
    /// The parameters of the function mean what the parameters of a constructor mean
    /// ([`Inject`]). The components are released when the function returns, also when it
    /// panics. What the function returns is returned, unless a release fails.
    pub fn run<F, R, P>(
        &self,
        module: &Module,
        activation: impl Into<Activation>,
        function: F,
    ) -> Result<R, Error>
    where
        F: Inject<R, P>,
    {
        let (plan, params) = self.plan_for(module, activation, &function)?;
        let locator = self.produce(&plan)?;
        let result = call_with(&locator, &params, function);
        locator.close()?;
        Ok(result)
    }

    /// The asynchronous form of [`Injector::run`]: the plan may have asynchronous steps, and
    /// what the function returns is awaited before the components are released.
    ///
    /// The future that the function returns must not keep a borrow of a parameter: an `async`
    /// block or an `async fn` that uses a parameter takes it as `Arc<T>`.
    pub async fn run_async<F, Fut, P>(
        &self,
        module: &Module,
        activation: impl Into<Activation>,
        function: F,
    ) -> Result<Fut::Output, Error>
    where
        F: Inject<Fut, P>,
        Fut: Future,
    {
        let (plan, params) = self.plan_for(module, activation, &function)?;
        let locator = self.produce_async(&plan).await?;
        match caught(async { call_with(&locator, &params, function).await }).await {
            Ok(result) => {
                locator.close_async().await?;
                Ok(result)
            }
            Err(panic) => {
                let _ = locator.inner().close_async().await;
                resume_unwind(panic)
            }
        }
    }

    /// Decides, without constructing anything, whether the module gives a valid plan for the
    /// roots under every activation; see [`Injector::verify_with`], which takes options.
    pub fn verify(&self, module: &Module, roots: impl Into<Roots>) -> Report {
        self.verify_with(module, roots, &Verify::new())
    }

    /// Decides, without constructing anything, whether the module gives a valid plan for the
    /// roots under every activation: under every combination of choices of the axes that the
    /// bindings mention, minus the combinations that the options exclude. The choices of an
    /// axis are those of its declaration, whether or not a binding mentions them.
    ///
    /// Verification does not try the activations one by one. It follows the roots through the
    /// bindings and keeps, for every key, the partial activations under which the key is
    /// needed, so its cost depends on how the conditions of the bindings interact and not on
    /// the number of activations.
    ///
    /// A failure comes with a counterexample: a complete activation under which
    /// [`Injector::plan`] fails in the way the failure says. A key that the module does not
    /// bind is missing unless the parent locator of the injector has it or the options name it
    /// as provided.
    ///
    /// Verification concerns complete activations. Planning under an activation that leaves an
    /// axis open can fail where every completion succeeds, because a decision may depend on the
    /// open axis.
    pub fn verify_with(
        &self,
        module: &Module,
        roots: impl Into<Roots>,
        options: &Verify,
    ) -> Report {
        let roots: Roots = roots.into();
        crate::verify::verify(module, roots.keys(), options, &|key| self.provides(key))
    }
}

/// Calls a function with components of a locator that was produced for its parameters.
fn call_with<F: Inject<R, P>, R, P>(locator: &Locator, params: &[ParamInfo], function: F) -> R {
    let arguments = arguments(locator.inner(), params, None).unwrap_or_else(|missing| {
        panic!("drist: internal error: the locator of a run has no {missing}, which was a root of its plan")
    });
    function.call(Args::new(&arguments))
}

/// What closing the locator of a run reports, as the error of the run.
pub(crate) fn closed(errors: Vec<crate::error::ReleaseError>) -> Result<(), Error> {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::Release(ReleaseErrors(errors)))
    }
}
