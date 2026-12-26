//! Tests of the library as a whole on generated modules: the planner against the recorded
//! answers of Scala distage, verification against planning under every activation, and
//! provisioning with a failure injected at every operation.

mod corpus;
mod gates;
mod rig;

use crate::{Binding, Error, Injector, Locator, Module, Plan, Report};

// What an application shares between threads.
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Module>();
    shared::<Binding>();
    shared::<Plan>();
    shared::<Injector>();
    shared::<Locator>();
    shared::<Report>();
    shared::<Error>();
};
