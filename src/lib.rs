//! drist: Dependency Resolution & Injection, Statically Typed. A port of
//! [distage](https://izumi.7mind.io/distage/), the dependency injection library of the Scala
//! project Izumi, to Rust.
//!
//! A [`Module`] describes every way to assemble an application: bindings say how a component is
//! made and under which choices of an [`Axis`] they apply. An [`Injector`] plans the components
//! that the roots need under an activation, without running a constructor, then constructs them
//! into a [`Locator`] and releases them in reverse order. [`Injector::verify`] decides whether
//! every activation gives a plan.
//!
//! ```
//! use drist::{Axis, Injector, Roots, make, module};
//!
//! #[derive(Clone, Copy, Axis)]
//! enum Mode { Live, Test }
//!
//! struct Clock { now: u64 }
//! struct Greeter { text: String }
//!
//! let app = module![
//!     make::<Clock>().tagged(Mode::Live).from(|| Clock { now: 1_700_000_000 }),
//!     make::<Clock>().tagged(Mode::Test).from(|| Clock { now: 0 }),
//!     make::<Greeter>().from(|clock: &Clock| Greeter { text: format!("hello at {}", clock.now) }),
//! ];
//!
//! let injector = Injector::new();
//! injector.verify(&app, Roots::of::<Greeter>()).into_result()?;
//! let text = injector.run(&app, Mode::Test, |greeter: &Greeter| greeter.text.clone())?;
//! assert_eq!(text, "hello at 0");
//! # Ok::<(), drist::Error>(())
//! ```
//!
//! The README of the repository introduces every feature; `docs/` holds the specification of
//! the selection of bindings, the role launcher ([`roles`]), the design decisions and the
//! architecture.

// lets the code that the macros generate, which names `::drist`, work inside this crate too
extern crate self as drist;

mod axis;
mod binding;
pub mod cli;
mod component;
mod dsl;
mod error;
mod factory;
mod fork;
mod functoid;
mod issue;
mod key;
mod latch;
mod locator;
mod module;
mod plan;
mod planner;
mod produce;
pub mod roles;
mod set;
pub(crate) mod solver;
mod subcontext;
#[cfg(test)]
mod tests;
mod verify;

pub use axis::{Activation, Axis, AxisInfo, Choice, ChoiceParseError, IntoChoices, parse_choices};
pub use binding::{Binding, BindingKind, Origin};
pub use component::{
    Acquired, AsyncLifecycle, BoxError, Component, Interface, IntoShared, Lifecycle, Outcome,
    ReleaseFn, ReleaseResult, Shared,
};
pub use dsl::{
    Bound, IntoBindings, Make, MakeSubcontext, Many, Modification, Modify, make, make_subcontext,
    many, modify,
};
pub use error::{
    DefinitionError, DefinitionErrors, Error, LookupError, PanicError, ProvisioningError,
    ProvisioningFailure, ReleaseError, ReleaseErrors, ReleaseFailure, SubcontextError,
};
pub use factory::FactoryFn;
pub use fork::{Fiber, FiberError, StopToken, fork};
pub use functoid::{
    Access, Borrowable, FirstParam, Functoid, Inject, IntoFunctoid, Param, ParamInfo,
};
pub use issue::{Issue, IssueKind, PlanningError};
pub use key::DIKey;
pub use locator::Locator;
pub use module::Module;
pub use plan::{Plan, Step, StepKind};
pub use planner::Roots;
pub use produce::Injector;
pub use set::Set;
pub use subcontext::{Run, Subcontext};
pub use verify::{Failure, Report, Verify};

#[cfg(feature = "macros")]
pub use drist_macros::{Axis, Component, interface};

#[doc(hidden)]
pub mod __private {
    pub use crate::component::markers;
    pub use crate::component::{AcquiredSettled, Made, ReleaseHandle, Settled};
    pub use crate::functoid::{Args, component_functoid};
}
