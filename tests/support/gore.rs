//! The fixtures of the tests that follow the test suite of the Go port: a repository, a logger,
//! a service, plugins, and the axes those tests use besides those of the parent module.

use std::fmt;
use std::sync::Arc;

use drist::{Activation, DIKey, Error, Injector, Issue, Module, Plan, Roots};

axis_by_hand!(Speed, "mode", [Fast = "fast", Slow = "slow"]);
axis_by_hand!(Scene, "scene", [Managed = "managed", Provided = "provided"]);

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

pub struct Dsn(pub String);

pub struct Service {
    pub repo: Arc<dyn Repository>,
    pub log: Arc<Logger>,
}

/// The error of [`new_pg_repo`], told apart by its type.
#[derive(Debug, PartialEq, Eq)]
pub struct EmptyDsn;

impl fmt::Display for EmptyDsn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("empty dsn")
    }
}

impl std::error::Error for EmptyDsn {}

pub fn new_pg_repo(dsn: &Dsn) -> Result<PgRepo, EmptyDsn> {
    if dsn.0.is_empty() {
        return Err(EmptyDsn);
    }
    Ok(PgRepo { dsn: dsn.0.clone() })
}

pub fn new_service(repo: Arc<dyn Repository>, log: Arc<Logger>) -> Service {
    Service { repo, log }
}

pub trait Plugin: Send + Sync {
    fn name(&self) -> String;
}
interface_by_hand!(Plugin);

pub struct NamedPlugin(pub &'static str);

impl Plugin for NamedPlugin {
    fn name(&self) -> String {
        self.0.to_string()
    }
}

pub fn new_audit_plugin(_: &Logger) -> NamedPlugin {
    NamedPlugin("audit")
}

/// A constructor that must not run: planning and verification work on declarations alone.
pub fn never<T>() -> T {
    panic!("a constructor ran where only declarations should be read")
}

/// The key of the string named `name`.
pub fn s(name: &str) -> DIKey {
    DIKey::named::<String>(name)
}

/// Binds the string named `name` to a constructor that must not run and that depends on the
/// strings named `deps`. Every call gives a binding of its own: the constructor captures the
/// name, so two calls with the same arguments are two definitions, as in the Go port.
pub fn bind(name: &str, deps: &[&str]) -> drist::Bound<String> {
    let own: Arc<str> = Arc::from(name);
    let mut bound = drist::make::<String>().named(name).from(move || -> String {
        let _ = &own;
        never()
    });
    for dependency in deps {
        bound = bound.add_dependency_named::<String>(*dependency);
    }
    bound
}

pub fn must_plan(
    module: &Module,
    activation: impl Into<Activation>,
    roots: impl Into<Roots>,
) -> Plan {
    match Injector::new().plan(module, activation, roots) {
        Ok(plan) => plan,
        Err(error) => panic!("planning failed: {error}"),
    }
}

/// The issues of a planning that must fail with a planning error.
pub fn plan_issues(
    module: &Module,
    activation: impl Into<Activation>,
    roots: impl Into<Roots>,
) -> Vec<Issue> {
    plan_issues_with(&Injector::new(), module, activation, roots)
}

pub fn plan_issues_with(
    injector: &Injector,
    module: &Module,
    activation: impl Into<Activation>,
    roots: impl Into<Roots>,
) -> Vec<Issue> {
    match injector.plan(module, activation, roots) {
        Err(Error::Planning(error)) => error.issues,
        Err(other) => panic!("a planning error expected, got {other}"),
        Ok(plan) => panic!("a planning error expected, got a plan:\n{plan}"),
    }
}

/// The step keys of a plan by their names, separated by spaces.
pub fn step_names(plan: &Plan) -> String {
    let names: Vec<&str> = plan
        .steps()
        .iter()
        .map(|step| step.key().name().unwrap_or("-"))
        .collect();
    names.join(" ")
}

/// The number of mistakes that validating the module finds; zero for a valid module.
pub fn definition_errors(module: &Module) -> usize {
    module
        .validate()
        .map_or_else(|errors| errors.0.len(), |()| 0)
}

/// The choices of a condition or an activation, in a canonical order, for comparisons.
pub fn choice_names(choices: &[drist::Choice]) -> Vec<String> {
    let mut names: Vec<String> = choices.iter().map(ToString::to_string).collect();
    names.sort();
    names
}
