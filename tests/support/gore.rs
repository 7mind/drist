//! The fixtures of the tests ported from Gore: its small application, a failure to inject, and
//! resources that write to a journal.
#![allow(dead_code)]

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use drist::{
    Activation, Bound, BoxError, DIKey, Injector, Locator, Module, PanicError, ReleaseError,
    ReleaseFailure, Roots, make,
};

use crate::support::Journal;

pub trait Repository: Send + Sync {
    fn get(&self, id: i32) -> String;
}
interface_by_hand!(Repository);

pub struct PgRepo {
    pub dsn: String,
}

impl Repository for PgRepo {
    fn get(&self, id: i32) -> String {
        format!("{}/{id}", self.dsn)
    }
}

pub struct Logger {
    pub prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dsn(pub String);

pub struct Service {
    pub repo: Arc<dyn Repository>,
    pub log: Arc<Logger>,
}

pub fn new_pg_repo(dsn: &Dsn) -> Result<PgRepo, Boom> {
    if dsn.0.is_empty() {
        return Err(Boom("empty dsn"));
    }
    Ok(PgRepo { dsn: dsn.0.clone() })
}

pub fn new_service(repo: Arc<dyn Repository>, log: Arc<Logger>) -> Service {
    Service { repo, log }
}

/// An error that a test injects; it is recognised by its type and its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boom(pub &'static str);

impl fmt::Display for Boom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Boom {}

/// Whether an error of the library is the injected one.
pub fn is_boom(cause: &BoxError, expected: Boom) -> bool {
    cause.downcast_ref::<Boom>() == Some(&expected)
}

/// The text a panic of a release carried, if the failure is such a panic.
pub fn panic_message(failure: &ReleaseFailure) -> Option<String> {
    match failure {
        ReleaseFailure::Failed(cause) => cause
            .downcast_ref::<PanicError>()
            .map(|panic| panic.message().to_string()),
        _ => None,
    }
}

/// Whether a release error is the injected failure of the release of a key.
pub fn release_failed_with(error: &ReleaseError, key: &DIKey, expected: Boom) -> bool {
    match &error.failure {
        ReleaseFailure::Failed(cause) => &error.key == key && is_boom(cause, expected),
        _ => false,
    }
}

/// The text a panic was started with.
pub fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a payload that is no text".to_string()
    }
}

/// The key of the component `String` with a name.
pub fn s(name: &str) -> DIKey {
    DIKey::named::<String>(name)
}

/// The named `String` key bound to a resource that records its acquisition and its release and
/// depends on the given named `String` keys.
pub fn res(journal: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (opened, closed) = (journal.clone(), journal.clone());
    let (open_name, close_name) = (name.to_string(), name.to_string());
    let mut bound = make::<String>().named(name).from_resource(
        move || {
            opened.write(format!("open {open_name}"));
            open_name.clone()
        },
        move |_: &String| closed.write(format!("close {close_name}")),
    );
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// Plans and produces, failing the test on an error.
pub fn must_produce(
    injector: &Injector,
    module: &Module,
    activation: impl Into<Activation>,
    roots: impl Into<Roots>,
) -> Locator {
    let plan = injector
        .plan(module, activation, roots)
        .unwrap_or_else(|error| panic!("planning failed: {error}"));
    injector
        .produce(&plan)
        .unwrap_or_else(|error| panic!("provisioning failed: {error}"))
}

/// The issues of a planning that must fail.
pub fn plan_issues(
    module: &Module,
    activation: impl Into<Activation>,
    roots: impl Into<Roots>,
) -> Vec<drist::Issue> {
    match Injector::new().plan(module, activation, roots) {
        Err(drist::Error::Planning(error)) => error.issues,
        Err(other) => panic!("a planning error expected, got {other}"),
        Ok(plan) => panic!("a planning error expected, got {plan}"),
    }
}
