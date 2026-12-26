//! The whole path once: plan, produce, release, verify, in both the synchronous and the
//! asynchronous form.

#[macro_use]
mod support;

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use drist::{
    AsyncLifecycle, DIKey, Error, Injector, IssueKind, Lifecycle, Module, ProvisioningFailure,
    ReleaseFailure, Roots, Set, StepKind, Verify, make, many, modify, module,
};
use support::*;

/// Runs a future that only waits on what is ready at once.
fn now<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

fn app() -> Module {
    module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(Postgres::connect),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(|| InMemory),
        make::<Service>().from(Service::new),
    ]
}

fn config() -> Module {
    module![make::<Config>().from_value(Config {
        dsn: "db.internal/shop".to_string()
    })]
}

#[test]
fn only_what_the_roots_need_is_planned_and_made() {
    let injector = Injector::new();
    let plan = injector
        .plan(&app(), Repo::Dummy, Roots::of::<Service>())
        .expect("the dummy assembly needs no Config");
    let keys: Vec<DIKey> = plan.steps().iter().map(|s| s.key().clone()).collect();
    assert_eq!(
        keys,
        vec![DIKey::of::<dyn Repository>(), DIKey::of::<Service>()]
    );
    let locator = injector.produce(&plan).expect("nothing can fail");
    assert_eq!(locator.keys(), keys);
    assert_eq!(
        locator
            .get::<Service>()
            .expect("a root")
            .repository
            .describe(),
        "memory"
    );
    assert!(locator.find::<Config>().is_none());
    locator.close().expect("nothing to release");
}

#[test]
fn planning_reports_the_missing_binding_with_its_path() {
    let error = Injector::new()
        .plan(&app(), Repo::Prod, Roots::of::<Service>())
        .expect_err("Config is not bound");
    let Error::Planning(error) = error else {
        panic!("{error}")
    };
    assert_eq!(error.issues.len(), 1);
    let issue = &error.issues[0];
    assert_eq!(issue.kind, IssueKind::MissingBinding);
    assert_eq!(issue.key, DIKey::of::<Config>());
    assert_eq!(
        issue.path,
        vec![
            DIKey::of::<Service>(),
            DIKey::of::<dyn Repository>(),
            DIKey::of::<Config>()
        ]
    );
    assert_eq!(issue.bindings.len(), 1);
}

#[test]
fn verification_finds_the_assembly_that_cannot_be_made() {
    let injector = Injector::new();
    let report = injector.verify(&app(), Roots::of::<Service>());
    assert!(!report.ok());
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].issue.kind, IssueKind::MissingBinding);
    assert_eq!(report.failures[0].counterexample.to_string(), "repo:prod");
    // the counterexample fails as the report says
    assert!(
        injector
            .plan(
                &app(),
                report.failures[0].counterexample.clone(),
                Roots::of::<Service>()
            )
            .is_err()
    );

    let fixed = module![app(), config()];
    assert!(injector.verify(&fixed, Roots::of::<Service>()).ok());
    // excluding the assembly that fails, or providing what it lacks, passes too
    assert!(
        injector
            .verify_with(
                &app(),
                Roots::of::<Service>(),
                &Verify::new().exclude(Repo::Prod)
            )
            .ok()
    );
    assert!(
        injector
            .verify_with(
                &app(),
                Roots::of::<Service>(),
                &Verify::new().provided::<Config>()
            )
            .ok()
    );
}

#[test]
fn run_plans_for_the_parameters_of_its_function() {
    let fixed = module![app(), config()];
    let described = Injector::new().run(
        &fixed,
        Repo::Prod,
        |service: &Service, config: Arc<Config>| {
            format!("{} / {}", service.repository.describe(), config.dsn)
        },
    );
    assert_eq!(
        described.expect("the production assembly"),
        "postgres at db.internal/shop / db.internal/shop"
    );
}

fn resources(journal: &Journal) -> Module {
    let (a, b, c) = (journal.clone(), journal.clone(), journal.clone());
    module![
        make::<Config>().from(move || {
            a.write("make config");
            let journal = a.clone();
            Lifecycle::new(
                Config {
                    dsn: "x".to_string(),
                },
                move || journal.write("release config"),
            )
        }),
        make::<Postgres>().from_resource(
            move |config: &Config| {
                b.write("connect");
                Postgres::connect(config)
            },
            {
                let journal = journal.clone();
                move |_: &Postgres| journal.write("disconnect")
            }
        ),
        make::<Service>().from(move |postgres: Arc<Postgres>| {
            c.write("make service");
            Service::new(postgres)
        }),
    ]
}

#[test]
fn what_was_acquired_is_released_in_reverse_order() {
    let journal = Journal::new();
    let injector = Injector::new();
    let plan = injector
        .plan(&resources(&journal), (), Roots::of::<Service>())
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    assert_eq!(journal.take(), ["make config", "connect", "make service"]);
    locator.close().expect("the releases succeed");
    assert_eq!(journal.take(), ["disconnect", "release config"]);

    // dropping a locator releases as closing does
    drop(injector.produce(&plan).expect("a locator"));
    assert_eq!(
        journal.take(),
        [
            "make config",
            "connect",
            "make service",
            "disconnect",
            "release config"
        ]
    );
}

#[test]
fn a_failing_constructor_releases_what_was_acquired_before_it() {
    let journal = Journal::new();
    let failing = resources(&journal).overridden_by(module![make::<Service>().from(
        |_: &Postgres| -> Result<Service, std::io::Error> {
            Err(std::io::Error::other("no service today"))
        }
    )]);
    let injector = Injector::new();
    let plan = injector
        .plan(&failing, (), Roots::of::<Service>())
        .expect("a plan");
    let error = injector.produce(&plan).expect_err("the constructor fails");
    match &error.failure {
        ProvisioningFailure::Constructor { key, cause, .. } => {
            assert_eq!(key, &DIKey::of::<Service>());
            assert_eq!(cause.to_string(), "no service today");
        }
        other => panic!("{other:?}"),
    }
    assert!(error.cleanup.is_empty());
    assert_eq!(
        journal.take(),
        ["make config", "connect", "disconnect", "release config"]
    );
}

#[test]
fn a_release_that_fails_does_not_stop_the_others() {
    let journal = Journal::new();
    let (a, b) = (journal.clone(), journal.clone());
    let module = module![
        make::<Config>().from(move || {
            let journal = a.clone();
            Lifecycle::new(Config { dsn: String::new() }, move || {
                journal.write("release config")
            })
        }),
        make::<Postgres>().from(move |config: &Config| {
            let journal = b.clone();
            Lifecycle::new(
                Postgres::connect(config),
                move || -> Result<(), std::io::Error> {
                    journal.write("release postgres");
                    Err(std::io::Error::other("stuck"))
                },
            )
        }),
        make::<InMemory>()
            .from(|_: &Postgres| Lifecycle::new(InMemory, || -> () { panic!("boom") })),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<InMemory>())
        .expect("a plan");
    let errors = injector
        .produce(&plan)
        .expect("a locator")
        .close()
        .expect_err("two releases fail");
    let keys: Vec<&DIKey> = errors.0.iter().map(|e| &e.key).collect();
    assert_eq!(keys, [&DIKey::of::<InMemory>(), &DIKey::of::<Postgres>()]);
    assert!(
        errors
            .0
            .iter()
            .all(|e| matches!(e.failure, ReleaseFailure::Failed(_)))
    );
    assert_eq!(journal.take(), ["release postgres", "release config"]);
}

#[test]
fn sets_and_modifications_follow_the_order_of_their_definition() {
    let module = module![
        many::<String>()
            .add_value("a".to_string())
            .add(|| "b".to_string())
            .tagged(Mode::Live)
            .add_ref::<String, _>(),
        make::<String>().from(|| "c".to_string()),
        modify::<String>().by(|text: &String| format!("{text}1")),
        modify::<String>()
            .by(|text: &String| format!("{text}2"))
            .tagged(Mode::Test),
        modify::<String>().by(|text: &String| format!("{text}3")),
    ];
    let read = |mode: Mode| {
        Injector::new()
            .run(&module, mode, |set: &Set<String>| {
                set.iter().map(|s| s.to_string()).collect::<Vec<_>>()
            })
            .expect("the set")
    };
    assert_eq!(read(Mode::Live), ["a", "b", "c13"]);
    assert_eq!(read(Mode::Test), ["a", "c123"]);
}

#[test]
fn a_child_takes_what_it_does_not_bind_from_its_parent() {
    let injector = Injector::new();
    let parent_plan = injector
        .plan(&config(), (), Roots::of::<Config>())
        .expect("a plan");
    let parent = injector.produce(&parent_plan).expect("the parent");
    let child_injector = Injector::inherit(&parent);
    let plan = child_injector
        .plan(&app(), Repo::Prod, Roots::of::<Service>())
        .expect("Config comes from the parent");
    assert_eq!(plan.imports(), [DIKey::of::<Config>()]);
    assert_eq!(
        plan.step(&DIKey::of::<Config>()).map(|s| s.kind()),
        Some(StepKind::Import)
    );
    let child = child_injector.produce(&plan).expect("the child");
    assert_eq!(
        child
            .get::<Service>()
            .expect("a root")
            .repository
            .describe(),
        "postgres at db.internal/shop"
    );
    // what comes from the parent is the parent's component, and is not the child's to list
    assert!(Arc::ptr_eq(
        &child.get::<Config>().expect("inherited"),
        &parent.get::<Config>().expect("its own")
    ));
    assert!(!child.keys().contains(&DIKey::of::<Config>()));
    child.close().expect("nothing to release");
    parent.close().expect("nothing to release");
    // a plan that needs the parent cannot be produced without it
    let error = injector.produce(&plan).expect_err("no parent");
    assert!(matches!(
        error.failure,
        ProvisioningFailure::MissingImport { .. }
    ));
}

async fn connect_later(config: Arc<Config>) -> Postgres {
    Postgres {
        dsn: config.dsn.clone(),
    }
}

fn asynchronous(journal: &Journal) -> Module {
    let journal = journal.clone();
    module![
        config(),
        make::<dyn Repository>().from(connect_later),
        make::<Service>().from(move |repository: Arc<dyn Repository>| {
            let journal = journal.clone();
            AsyncLifecycle::new(Service::new(repository), move || async move {
                journal.write("stopped")
            })
        }),
    ]
}

#[test]
fn a_plan_with_asynchronous_steps_is_refused_by_the_synchronous_calls_before_anything_runs() {
    let journal = Journal::new();
    let injector = Injector::new();
    let plan = injector
        .plan(&asynchronous(&journal), (), Roots::of::<Service>())
        .expect("a plan");
    assert!(plan.is_async());
    let error = injector.produce(&plan).expect_err("asynchronous");
    match error.failure {
        ProvisioningFailure::Asynchronous { keys } => {
            assert_eq!(
                keys,
                [DIKey::of::<dyn Repository>(), DIKey::of::<Service>()]
            );
        }
        other => panic!("{other:?}"),
    }
    let refused = injector.run(&asynchronous(&journal), (), |_: &Service| ());
    assert!(matches!(refused, Err(Error::Provisioning(_))));
    assert!(journal.lines().is_empty());
}

#[test]
fn the_asynchronous_calls_await_constructors_and_releases() {
    let journal = Journal::new();
    let injector = Injector::new();
    let module = asynchronous(&journal);
    let described = now(
        injector.run_async(&module, (), |service: Arc<Service>| async move {
            service.repository.describe()
        }),
    );
    assert_eq!(
        described.expect("the asynchronous assembly"),
        "postgres at db.internal/shop"
    );
    assert_eq!(journal.take(), ["stopped"]);

    // a locator with an asynchronous release says so when it is closed synchronously
    let plan = injector
        .plan(&module, (), Roots::of::<Service>())
        .expect("a plan");
    let locator = now(injector.produce_async(&plan)).expect("a locator");
    let errors = locator.close().expect_err("the release did not run");
    assert!(matches!(errors.0[0].failure, ReleaseFailure::NeedsAsync));
    assert!(journal.lines().is_empty());
}

/// A component that says when it is destroyed.
struct Tracked {
    name: &'static str,
    journal: Journal,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.journal.write(format!("drop {}", self.name));
    }
}

// each holds what says when it is destroyed
struct First(#[allow(dead_code)] Tracked);
struct Second(#[allow(dead_code)] Tracked);
struct Third(#[allow(dead_code)] Tracked);

fn tracked(journal: &Journal, name: &'static str) -> Tracked {
    Tracked {
        name,
        journal: journal.clone(),
    }
}

fn release(journal: &Journal, name: &'static str) -> impl FnOnce() + Send + 'static {
    let journal = journal.clone();
    move || journal.write(format!("release {name}"))
}

#[test]
fn a_locator_lets_go_of_a_component_after_its_release_and_before_what_it_was_made_from() {
    let journal = Journal::new();
    let (a, b, c) = (journal.clone(), journal.clone(), journal.clone());
    // every component is made after the one before it and keeps no handle to it
    let module = module![
        make::<First>()
            .from(move || Lifecycle::new(First(tracked(&a, "first")), release(&a, "first"))),
        make::<Second>().from(move |_: &First| Lifecycle::new(
            Second(tracked(&b, "second")),
            release(&b, "second")
        )),
        make::<Third>().from(move |_: &Second| Third(tracked(&c, "third"))),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<Third>())
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    assert!(journal.lines().is_empty());
    locator.close().expect("the releases succeed");
    assert_eq!(
        journal.take(),
        [
            "drop third",
            "release second",
            "drop second",
            "release first",
            "drop first"
        ]
    );
}
