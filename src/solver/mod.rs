//! The activation semantics of distage on an abstract problem: keys and axes are small integers,
//! a binding is a kind, a set of axis points and a list of dependencies.
//!
//! Nothing here knows about Rust types, constructors or modules. [`Compiled::solve`] plans the
//! roots under one activation; [`Compiled::verify`] decides whether planning succeeds under every
//! permitted complete activation without enumerating them.

// The planner is the user of this module; the coordinator removes this when it lands.
#![allow(dead_code, unused_imports)]

mod problem;
mod solve;
mod verify;

#[cfg(test)]
mod tests;

pub use problem::{
    Activation, Binding, Compiled, Defect, Kind, Point, Problem, ProblemError, State, complete,
    eval,
};
pub use solve::{Issue, IssueKind, Solution, Status};
pub use verify::{DEFAULT_BUDGET, Finding, Verdict, VerifyOptions};
