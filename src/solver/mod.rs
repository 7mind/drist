//! The activation semantics of distage on an abstract problem: keys and axes are small integers,
//! a binding is a kind, a set of axis points and a list of dependencies.
//!
//! Nothing here knows about Rust types, constructors or modules. [`Compiled::solve`] plans the
//! roots under one activation; [`Compiled::verify`] decides whether planning succeeds under every
//! permitted complete activation without enumerating them.

mod problem;
mod solve;
mod verify;

#[cfg(test)]
pub(crate) mod tests;

pub use problem::{Activation, Binding, Compiled, Kind, Point, Problem};
// what only the tests of the solver use
#[cfg(test)]
pub use problem::{Defect, State, complete, eval};
pub use solve::{Issue, IssueKind, Solution, Status};
#[cfg(test)]
pub use verify::Verdict;
pub use verify::{Finding, VerifyOptions};
