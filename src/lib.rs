//! drist: Dependency Resolution & Injection, Statically Typed.
//!
//! A port of [distage](https://izumi.7mind.io/distage/), the dependency injection library of the
//! Scala project Izumi, to Rust.

// the planner and the provisioner, which use the rest of the definition layer, are not written yet
#![allow(dead_code)]

// lets the code that the macros generate, which names `::drist`, work inside this crate too
extern crate self as drist;

mod axis;
mod binding;
pub mod cli;
mod component;
mod dsl;
mod error;
mod functoid;
mod key;
mod module;
mod set;
pub(crate) mod solver;
mod subcontext;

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
pub use error::{DefinitionError, DefinitionErrors};
pub use functoid::{
    Access, Borrowable, FirstParam, Functoid, Inject, IntoFunctoid, Param, ParamInfo,
};
pub use key::DIKey;
pub use module::Module;
pub use set::Set;
pub use subcontext::Subcontext;

#[cfg(feature = "macros")]
pub use drist_macros::{Axis, Component, interface};

#[doc(hidden)]
pub mod __private {
    pub use crate::component::markers;
    pub use crate::component::{AcquiredSettled, Made, ReleaseHandle, Settled};
    pub use crate::functoid::{Args, component_functoid};
}
