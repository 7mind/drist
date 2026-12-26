//! drist: Dependency Resolution & Injection, Statically Typed.
//!
//! A port of [distage](https://izumi.7mind.io/distage/), the dependency injection library of the
//! Scala project Izumi, to Rust.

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
    ReleaseFn, ReleaseResult,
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
