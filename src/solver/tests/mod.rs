mod conformance;
mod depth;
mod gore_corpus;
mod notation;
mod solve_test;
mod support;
mod upstream_corpus;
mod verify_test;

// A compiled problem is shared between threads that plan and verify at the same time.
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<super::Compiled>();
};
