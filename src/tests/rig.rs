//! Generated models as real modules whose providers are driven by a rig: it numbers their
//! invocations, makes one of them fail, and records acquisitions and releases.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use crate::axis::{Activation, Axis, AxisInfo, Choice};
use crate::binding::{
    Annotation, Binding, BindingData, BindingKind, MadeErased, Origin, Produced, Provider,
    ProviderCall, SetAssembler,
};
use crate::component::{BoxError, Release, erase, unerase};
use crate::functoid::{Access, Identity, ParamInfo};
use crate::key::DIKey;
use crate::module::Module;
use crate::set::Set;
use crate::solver::tests::conformance::{BindKind, Model, NamedActivation};

macro_rules! axis {
    ($name:ident, $text:literal) => {
        #[derive(Clone, Copy)]
        enum $name {
            V0,
            V1,
            V2,
        }
        impl Axis for $name {
            const NAME: &'static str = $text;
            const CHOICES: &'static [&'static str] = &["v0", "v1", "v2"];
            fn index(self) -> usize {
                self as usize
            }
        }
        // every variant is a choice by name; none is written out
        const _: [$name; 3] = [$name::V0, $name::V1, $name::V2];
    };
}

axis!(X0, "x0");
axis!(X1, "x1");
axis!(X2, "x2");
axis!(X3, "x3");

/// The axis that stands for an axis of a model. The models have up to four axes of up to three
/// choices each.
fn axis(name: &str) -> AxisInfo {
    match name {
        "x0" => AxisInfo::of::<X0>(),
        "x1" => AxisInfo::of::<X1>(),
        "x2" => AxisInfo::of::<X2>(),
        "x3" => AxisInfo::of::<X3>(),
        other => panic!("the rig has no axis {other}"),
    }
}

pub fn choice(axis_name: &str, value: &str) -> Choice {
    axis(axis_name)
        .choice(value)
        .unwrap_or_else(|| panic!("the rig has no choice {axis_name}:{value}"))
}

pub fn activation(named: &NamedActivation) -> Activation {
    Activation::of(
        named
            .iter()
            .map(|(axis, value)| choice(axis, value))
            .collect::<Vec<Choice>>(),
    )
}

/// Every complete activation over the given axes.
pub fn complete_activations(axes: &[AxisInfo]) -> Vec<Activation> {
    let mut out = vec![Activation::empty()];
    for axis in axes {
        let mut next = Vec::new();
        for activation in &out {
            for name in axis.choices() {
                let choice = axis.choice(name).expect("a choice of the axis");
                next.push(activation.clone().with(choice));
            }
        }
        out = next;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    None,
    Error,
    Panic,
}

/// What a provider of the rig fails with when it is told to.
#[derive(Debug)]
pub struct Injected;

impl fmt::Display for Injected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("injected failure")
    }
}

impl std::error::Error for Injected {}

/// What a release of the rig fails with when it is told to.
#[derive(Debug)]
pub struct InjectedRelease;

impl fmt::Display for InjectedRelease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("injected release failure")
    }
}

impl std::error::Error for InjectedRelease {}

pub const INJECTED_PANIC: &str = "injected panic";

struct State {
    ops: usize,
    fail_at: Option<usize>,
    mode: Failure,
    fail_release: Option<String>,
    events: Vec<String>,
}

#[derive(Clone)]
pub struct Rig {
    state: Arc<Mutex<State>>,
}

impl Rig {
    pub fn new() -> Rig {
        Rig {
            state: Arc::new(Mutex::new(State {
                ops: 0,
                fail_at: None,
                mode: Failure::None,
                fail_release: None,
                events: Vec::new(),
            })),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets what happened; the invocation `fail_at` will fail in the given way, and the
    /// release of `fail_release` will fail.
    pub fn start(&self, fail_at: Option<usize>, mode: Failure, fail_release: Option<&str>) {
        let mut state = self.state();
        state.ops = 0;
        state.fail_at = fail_at;
        state.mode = mode;
        state.fail_release = fail_release.map(str::to_string);
        state.events.clear();
    }

    pub fn fail_release(&self, id: Option<&str>) {
        self.state().fail_release = id.map(str::to_string);
    }

    pub fn ops(&self) -> usize {
        self.state().ops
    }

    pub fn events(&self) -> Vec<String> {
        self.state().events.clone()
    }

    pub fn clear_events(&self) {
        self.state().events.clear();
    }

    /// Called by every provider when it runs.
    fn op(&self, id: &str) -> Result<(), BoxError> {
        let failure = {
            let mut state = self.state();
            let number = state.ops;
            state.ops += 1;
            if Some(number) == state.fail_at {
                state.mode
            } else {
                state.events.push(format!("acq {id}"));
                Failure::None
            }
        };
        match failure {
            Failure::None => Ok(()),
            Failure::Error => Err(Box::new(Injected)),
            Failure::Panic => panic!("{INJECTED_PANIC}"),
        }
    }

    fn released(&self, id: &str) -> Result<(), BoxError> {
        let mut state = self.state();
        state.events.push(format!("rel {id}"));
        if state.fail_release.as_deref() == Some(id) {
            Err(Box::new(InjectedRelease))
        } else {
            Ok(())
        }
    }
}

/// Decides, from the id alone, whether a provider of the rig acquires something.
pub fn holds_resource(id: &str) -> bool {
    id.bytes().map(usize::from).sum::<usize>() % 3 != 0
}

/// A future that is pending once, so that an asynchronous provider really waits.
struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        context.waker().wake_by_ref();
        Poll::Pending
    }
}

/// How a binding of a rig module is known to the tests: the id of its model binding, or for an
/// element that refers to another key, what the recorded answers call it.
#[derive(PartialEq)]
struct Label(String);

pub fn label(binding: &Binding) -> &str {
    &binding
        .annotation::<Label>()
        .expect("every binding of a rig module has a label")
        .0
}

/// The module of a model.
pub struct RigModule {
    pub module: Module,
    pub roots: Vec<DIKey>,
    sets: Vec<String>,
}

impl RigModule {
    /// The key that stands for a key of the model: a named `String`, or for a set a named
    /// `Set<String>`.
    pub fn key(&self, name: &str) -> DIKey {
        key(&self.sets, name)
    }
}

fn key(sets: &[String], name: &str) -> DIKey {
    if sets.iter().any(|s| s == name) {
        DIKey::named::<Set<String>>(name)
    } else {
        DIKey::named::<String>(name)
    }
}

#[track_caller]
fn binding(
    key: DIKey,
    kind: BindingKind,
    tags: Vec<Choice>,
    provider: Option<Provider>,
    text: String,
    assemble: Option<SetAssembler>,
) -> Binding {
    Binding(Arc::new(BindingData {
        key,
        kind,
        tags,
        provider,
        origin: Origin::caller(),
        annotations: vec![Annotation::new(Label(text))],
        defects: Vec::new(),
        sub: None,
        assemble,
    }))
}

/// The provider that hands on the component of another key: an element that is a reference.
fn reference(target: DIKey) -> Provider {
    let call: ProviderCall = Arc::new(|args| {
        Produced::Ready(Ok(MadeErased {
            value: Arc::clone(args.erased(0)),
            release: None,
        }))
    });
    Provider {
        params: vec![ParamInfo {
            key: target,
            access: Access::Shared,
        }],
        passed: 1,
        name: Arc::from("reference"),
        is_async: false,
        identity: Identity::of_allocation(&call),
        call,
    }
}

/// A provider that the rig drives. The component it makes is its id; a modification appends its
/// id to the component it receives.
fn provider(
    rig: &Rig,
    id: &str,
    modifies: Option<&DIKey>,
    deps: Vec<DIKey>,
    asynchronous: bool,
) -> Provider {
    let mut params = Vec::new();
    if let Some(own) = modifies {
        params.push(ParamInfo {
            key: own.clone(),
            access: Access::Shared,
        });
    }
    let passed = params.len();
    params.extend(deps.into_iter().map(|key| ParamInfo {
        key,
        access: Access::OrderOnly,
    }));
    let (rig, id, modifies) = (rig.clone(), id.to_string(), modifies.is_some());
    let holds = holds_resource(&id);
    let name: Arc<str> = Arc::from(id.as_str());
    let call: ProviderCall = Arc::new(move |args| {
        let so_far = modifies.then(|| (**unerase::<String>(args.erased(0))).clone());
        let (rig, id) = (rig.clone(), id.clone());
        let make = move || -> Result<MadeErased, BoxError> {
            rig.op(&id)?;
            let value = match so_far {
                Some(so_far) => format!("{so_far}+{id}"),
                None => id.clone(),
            };
            let release = holds.then(|| {
                if asynchronous {
                    Release::Async(Box::new(move || {
                        Box::pin(async move {
                            YieldOnce(false).await;
                            rig.released(&id)
                        })
                    }))
                } else {
                    Release::Sync(Box::new(move || rig.released(&id)))
                }
            });
            Ok(MadeErased {
                value: erase(Arc::new(value)),
                release,
            })
        };
        if asynchronous {
            Produced::Pending(Box::pin(async move {
                YieldOnce(false).await;
                make()
            }))
        } else {
            Produced::Ready(make())
        }
    });
    Provider {
        params,
        passed,
        name,
        is_async: asynchronous,
        identity: Identity::of_allocation(&call),
        call,
    }
}

/// Builds the module of a model. With `asynchronous`, every provider and every release waits
/// once before it does its work.
pub fn rig_module(model: &Model, rig: &Rig, asynchronous: bool) -> RigModule {
    let sets = model.sets.clone();
    let mut module = Module::new();
    for set in &sets {
        let declaration = binding(
            key(&sets, set),
            BindingKind::Set,
            Vec::new(),
            None,
            format!("set {set}"),
            Some(Set::<String>::assemble),
        );
        module = module.with(declaration);
    }
    for bind in &model.binds {
        let own = key(&sets, &bind.key);
        let tags: Vec<Choice> = bind
            .tags
            .iter()
            .map(|tag| choice(&tag.axis, &tag.value))
            .collect();
        let deps: Vec<DIKey> = bind.deps.iter().map(|dep| key(&sets, dep)).collect();
        let made = match (bind.kind, &bind.weak, &bind.reference) {
            (BindKind::Plain, _, _) => binding(
                own,
                BindingKind::Make,
                tags,
                Some(provider(rig, &bind.id, None, deps, asynchronous)),
                bind.id.clone(),
                None,
            ),
            (BindKind::Mutator, _, _) => {
                let provider = provider(rig, &bind.id, Some(&own), deps, asynchronous);
                binding(
                    own,
                    BindingKind::Modify,
                    tags,
                    Some(provider),
                    bind.id.clone(),
                    None,
                )
            }
            (BindKind::SetElement, Some(target), _) => binding(
                own,
                BindingKind::WeakElement,
                tags,
                Some(reference(key(&sets, target))),
                format!("weak:{target}"),
                None,
            ),
            (BindKind::SetElement, None, Some(target)) => binding(
                own,
                BindingKind::Element,
                tags,
                Some(reference(key(&sets, target))),
                format!("ref:{target}"),
                None,
            ),
            (BindKind::SetElement, None, None) => binding(
                own,
                BindingKind::Element,
                tags,
                Some(provider(rig, &bind.id, None, deps, asynchronous)),
                bind.id.clone(),
                None,
            ),
        };
        module = module.with(made);
    }
    let roots = model.roots.iter().map(|root| key(&sets, root)).collect();
    RigModule {
        module,
        roots,
        sets,
    }
}
