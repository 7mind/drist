//! Functoids, after the functoid tests of the Go port: what a functoid needs, how it is called,
//! names of parameters, combinators, and the shapes of resources.

#[macro_use]
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use drist::{
    Access, DIKey, Error, Functoid, Injector, Lifecycle, Module, ProvisioningFailure, make, module,
};
use support::Journal;
use support::gore::*;

/// Calls a functoid with the components of a module.
fn run<R: 'static>(module: &Module, functoid: Functoid<R>) -> R {
    Injector::new()
        .run(module, (), functoid)
        .unwrap_or_else(|e| panic!("the run failed: {e}"))
}

/// The number of mistakes of a functoid; it is told by running it, which refuses a faulty
/// functoid before anything is planned.
fn defects<R: 'static>(functoid: Functoid<R>) -> usize {
    match Injector::new().run(&Module::new(), (), functoid) {
        Err(Error::Definition(errors)) => errors.0.len(),
        _ => 0,
    }
}

fn repository_and_logger(dsn: &str, prefix: &str) -> Module {
    module![
        make::<dyn Repository>().from_value(PgRepo {
            dsn: dsn.to_string()
        }),
        make::<Logger>().from_value(Logger {
            prefix: prefix.to_string()
        }),
    ]
}

// ---- extraction ----

#[test]
fn of_extracts_dependencies_without_calling_the_constructor() {
    let called = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&called);
    let ctor = move |repo: Arc<dyn Repository>, log: Arc<Logger>| {
        seen.store(true, Ordering::SeqCst);
        new_service(repo, log)
    };
    let f = Functoid::of(ctor);
    assert!(
        !called.load(Ordering::SeqCst),
        "extraction called the constructor"
    );
    assert_eq!(
        f.dependencies(),
        [DIKey::of::<dyn Repository>(), DIKey::of::<Logger>()]
    );
    let lg = Arc::new(Logger {
        prefix: "x".to_string(),
    });
    let m = module![
        make::<dyn Repository>().from_value(PgRepo {
            dsn: "d".to_string()
        }),
        make::<Logger>().from_value(Arc::clone(&lg)),
    ];
    let service = run(&m, f);
    assert!(Arc::ptr_eq(&service.log, &lg));
    assert_eq!(service.repo.get(1), "d/1");
    assert!(
        Functoid::of(new_service).name().ends_with("new_service"),
        "{}",
        Functoid::of(new_service).name()
    );
}

#[test]
fn constructor_error_propagates() {
    let empty = module![make::<Dsn>().from_value(Dsn(String::new()))];
    let typed = Functoid::of(new_pg_repo)
        .map(|r: Result<PgRepo, EmptyDsn>| r.map(|p| Box::new(p) as Box<dyn Repository>));
    let cases: Vec<(&str, Module)> = vec![
        (
            "a function",
            module![empty.clone(), make::<dyn Repository>().from(new_pg_repo)],
        ),
        (
            "a mapped functoid",
            module![empty.clone(), make::<dyn Repository>().from(typed)],
        ),
    ];
    for (name, m) in cases {
        let injector = Injector::new();
        let plan = injector
            .plan(&m, (), DIKey::of::<dyn Repository>())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let error = injector
            .produce(&plan)
            .expect_err("the constructor refuses an empty DSN");
        match error.failure {
            ProvisioningFailure::Constructor { key, cause, .. } => {
                assert_eq!(key, DIKey::of::<dyn Repository>(), "{name}");
                assert_eq!(cause.downcast_ref::<EmptyDsn>(), Some(&EmptyDsn), "{name}");
            }
            other => panic!("{name}: {other:?}"),
        }
    }
    // what is not there is found before anything runs
    match Injector::new().run(&Module::new(), (), Functoid::of(new_service)) {
        Err(Error::Planning(error)) => {
            assert_eq!(error.issues.len(), 2, "{error}");
        }
        other => panic!("a planning error expected: {:?}", other.err()),
    }
}

#[test]
fn typed_adapters_infer_their_type_parameters() {
    let f = Functoid::of(new_service);
    assert_eq!(
        f.dependencies(),
        [DIKey::of::<dyn Repository>(), DIKey::of::<Logger>()]
    );
    assert!(f.name().ends_with("new_service"), "{}", f.name());
    assert_eq!(run(&Module::new(), Functoid::of(|| 7)), 7);
    let ten = Functoid::of(
        |a: &i32,
         b: &i32,
         c: &i32,
         d: &i32,
         e: &i32,
         f: &i32,
         g: &i32,
         h: &i32,
         i: &i32,
         j: &i32| a + b + c + d + e + f + g + h + i + j,
    );
    assert_eq!(ten.params().len(), 10, "ten positions");
    assert_eq!(ten.dependencies().len(), 1, "one dependency");
    assert_eq!(run(&module![make::<i32>().from_value(3)], ten), 30);
}

// ---- names ----

struct Replication {
    primary: Arc<PgRepo>,
    replica: Arc<PgRepo>,
}

fn replication() -> Functoid<Replication> {
    Functoid::of(|primary: Arc<PgRepo>, replica: Arc<PgRepo>| Replication { primary, replica })
}

fn primary_and_replica() -> Module {
    module![
        make::<PgRepo>().named("primary").from_value(PgRepo {
            dsn: "a".to_string()
        }),
        make::<PgRepo>().named("replica").from_value(PgRepo {
            dsn: "b".to_string()
        }),
    ]
}

#[test]
fn repeated_types_and_names() {
    let base = replication();
    assert_eq!(base.params().len(), 2, "two positions");
    assert_eq!(base.dependencies().len(), 1, "one dependency");
    assert_eq!(
        defects(base.clone().annotate_type::<PgRepo>("primary")),
        1,
        "ambiguous type"
    );
    assert_eq!(
        defects(base.clone().annotate_type::<Logger>("x")),
        1,
        "absent type"
    );
    assert_eq!(
        defects(base.clone().annotate_arg(2, "x")),
        1,
        "position out of range"
    );

    let named = base
        .clone()
        .annotate_arg(0, "primary")
        .annotate_arg(1, "replica");
    let want = [
        DIKey::named::<PgRepo>("primary"),
        DIKey::named::<PgRepo>("replica"),
    ];
    assert_eq!(named.dependencies(), want);
    let r = run(&primary_and_replica(), named);
    assert_eq!(
        (r.primary.dsn.as_str(), r.replica.dsn.as_str()),
        ("a", "b"),
        "arguments swapped"
    );
    assert_eq!(
        base.params()[0].key().name(),
        None,
        "annotation changed its operand"
    );

    // once one of two parameters is named, the type identifies the other
    let one = base
        .annotate_arg(0, "primary")
        .annotate_type::<PgRepo>("replica");
    assert_eq!(one.dependencies(), want);
    assert_eq!(
        DIKey::named::<PgRepo>("primary").to_string(),
        "PgRepo@primary"
    );
    assert_eq!(DIKey::of::<i32>().with_name("n"), DIKey::named::<i32>("n"));
}

#[test]
#[ignore = "defect: an empty name is accepted; it makes a key that is neither the unnamed key nor a name"]
fn an_empty_name_is_a_mistake() {
    assert_eq!(defects(replication().annotate_arg(0, "")), 1, "empty name");
}

// ---- combinators ----

#[test]
fn combinators_preserve_dependencies_and_positions() {
    let fa = Functoid::of(|d: &Dsn, l: &Logger| format!("{}:{}", d.0, l.prefix));
    let fb = Functoid::of(|l: &Logger, n: &i32| format!("{}#{n}", l.prefix));
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let z = fa.add_dependency::<f64>().map2(fb, move |a, b| {
        counted.fetch_add(1, Ordering::SeqCst);
        format!("{a}|{b}")
    });
    let keys: Vec<DIKey> = z.params().iter().map(|p| p.key().clone()).collect();
    assert_eq!(
        keys,
        [
            DIKey::of::<Dsn>(),
            DIKey::of::<Logger>(),
            DIKey::of::<f64>(),
            DIKey::of::<Logger>(),
            DIKey::of::<i32>()
        ]
    );
    assert_eq!(z.dependencies().len(), 4);
    assert_eq!(z.params()[2].access(), Access::OrderOnly);
    let world = module![
        make::<Dsn>().from_value(Dsn("d".to_string())),
        make::<Logger>().from_value(Logger {
            prefix: "L".to_string()
        }),
        make::<i32>().from_value(7),
    ];
    // the added dependency is needed, although nothing receives it
    match Injector::new().run(&world, (), z.clone()) {
        Err(Error::Planning(error)) => {
            assert_eq!(error.issues.len(), 1, "{error}");
            assert_eq!(error.issues[0].key, DIKey::of::<f64>());
        }
        other => panic!("the added dependency is missing: {:?}", other.err()),
    }
    let with_float = module![world.clone(), make::<f64>().from_value(1.5)];
    assert_eq!(run(&with_float, z), "d:L|L#7");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // a functoid zipped with itself: one dependency, two computations
    let n = Arc::new(AtomicUsize::new(0));
    let counted = Functoid::of(move |_: &Logger| n.fetch_add(1, Ordering::SeqCst) + 1);
    let zz = counted.clone().zip(counted);
    assert_eq!(zz.dependencies().len(), 1);
    assert_eq!(run(&world, zz), (1, 2));

    // a mistake survives composition
    assert_eq!(
        defects(Functoid::of(|| 1).annotate_arg(0, "x").map(|i| i)),
        1
    );
    assert_eq!(
        defects(Functoid::pure(1).map2(Functoid::of(|| 2).annotate_arg(3, "x"), |a, b| a + b)),
        1
    );
    assert_eq!(
        defects(
            Functoid::of(|| 1)
                .annotate_arg(0, "x")
                .zip(Functoid::of(|| 2).annotate_arg(0, "y"))
        ),
        2
    );

    // identity summons a component, also a named one as another type
    assert_eq!(
        Functoid::<Arc<Logger>>::identity().dependencies(),
        [DIKey::of::<Logger>()]
    );
    let repo = Arc::new(PgRepo {
        dsn: "m".to_string(),
    });
    let reference = Functoid::<Arc<PgRepo>>::identity()
        .annotate_arg(0, "main")
        .map(|p| p as Arc<dyn Repository>);
    assert_eq!(reference.dependencies(), [DIKey::named::<PgRepo>("main")]);
    let got = run(
        &module![make::<PgRepo>().named("main").from_value(Arc::clone(&repo))],
        reference,
    );
    assert_eq!(
        Arc::as_ptr(&got) as *const (),
        Arc::as_ptr(&repo) as *const (),
        "the reference returned another object"
    );
}

// ---- resources ----

#[derive(Debug, PartialEq, Eq)]
struct Boom;

impl std::fmt::Display for Boom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("boom")
    }
}

impl std::error::Error for Boom {}

#[test]
fn resource_shapes() {
    let journal = Journal::new();
    let open = |j: &Journal, name: &str| {
        j.write(format!("open {name}"));
        PgRepo {
            dsn: name.to_string(),
        }
    };
    let shapes: Vec<(&str, Module)> = {
        let (a1, a2) = (journal.clone(), journal.clone());
        let (b1, b2) = (journal.clone(), journal.clone());
        let c = journal.clone();
        let d = journal.clone();
        let e = journal.clone();
        vec![
            (
                "release by reference",
                module![make::<dyn Repository>().from_resource(
                    move |_: &Dsn| open(&a1, "a"),
                    move |r: &PgRepo| a2.write(format!("close {}", r.dsn)),
                )],
            ),
            (
                "fallible acquire, release of a shared handle that can fail",
                module![make::<dyn Repository>().from_resource(
                    move |_: &Dsn| -> Result<PgRepo, Boom> { Ok(open(&b1, "b")) },
                    move |r: Arc<PgRepo>| -> Result<(), Boom> {
                        b2.write(format!("close {}", r.dsn));
                        Ok(())
                    },
                )],
            ),
            (
                "lifecycle result",
                module![make::<dyn Repository>().from(move |_: &Dsn| {
                    let release = c.clone();
                    Lifecycle::new(open(&c, "c"), move || release.write("close c"))
                })],
            ),
            (
                "lifecycle, fallible",
                module![make::<dyn Repository>().from(
                    move |_: &Dsn| -> Result<Lifecycle<PgRepo>, Boom> {
                        let release = d.clone();
                        Ok(Lifecycle::new(open(&d, "d"), move || {
                            release.write("close d")
                        }))
                    }
                )],
            ),
            (
                "lifecycle with a release that can fail",
                module![make::<dyn Repository>().from(move |_: &Dsn| {
                    let release = e.clone();
                    Lifecycle::new(open(&e, "e"), move || -> Result<(), Boom> {
                        release.write("close e");
                        Ok(())
                    })
                })],
            ),
        ]
    };
    for (name, definition) in shapes {
        let binding = definition.bindings()[0].clone();
        assert!(binding.defects().is_empty(), "{name}: {binding}");
        assert_eq!(binding.dependencies(), [DIKey::of::<Dsn>()], "{name}");
        let m = module![definition, make::<Dsn>().from_value(Dsn("x".to_string()))];
        let injector = Injector::new();
        let plan = injector
            .plan(&m, (), DIKey::of::<dyn Repository>())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let locator = injector
            .produce(&plan)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            journal.lines().len(),
            1,
            "{name}: released before being asked"
        );
        locator.close().unwrap_or_else(|e| panic!("{name}: {e}"));
        let events = journal.take();
        assert_eq!(events.len(), 2, "{name}: {events:?}");
        assert!(events[1].starts_with("close "), "{name}: {events:?}");
    }

    // a lifecycle without a release
    let pure = module![make::<i32>().from(|| Lifecycle::pure(5))];
    assert_eq!(
        *Injector::new()
            .run(&pure, (), |i: Arc<i32>| i)
            .expect("pure"),
        5
    );

    // failures: nothing to release
    let (j1, j2) = (journal.clone(), journal.clone());
    let failing: Vec<(&str, Module)> = vec![
        (
            "acquire fails",
            module![make::<PgRepo>().from_resource(
                || -> Result<PgRepo, Boom> { Err(Boom) },
                move |_: &PgRepo| j1.write("close"),
            )],
        ),
        (
            "constructor of a lifecycle fails",
            module![
                make::<PgRepo>().from(move || -> Result<Lifecycle<PgRepo>, Boom> {
                    let _ = &j2;
                    Err(Boom)
                })
            ],
        ),
    ];
    for (name, m) in failing {
        let injector = Injector::new();
        let plan = injector
            .plan(&m, (), DIKey::of::<PgRepo>())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let error = injector.produce(&plan).expect_err(name);
        match &error.failure {
            ProvisioningFailure::Constructor { cause, .. } => {
                assert_eq!(cause.downcast_ref::<Boom>(), Some(&Boom), "{name}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert!(error.cleanup.is_empty(), "{name}");
        assert!(journal.take().is_empty(), "{name}: something was released");
    }
}

#[test]
fn composition_keeps_releases() {
    let journal = Journal::new();
    let resource = |name: &'static str| {
        let j = journal.clone();
        Functoid::of(move || {
            j.write(format!("open {name}"));
            let release = j.clone();
            Lifecycle::new(name.to_string(), move || {
                release.write(format!("close {name}"))
            })
        })
    };
    // a map over the functoid that keeps the lifecycle keeps the release
    let upper = resource("a").map(|lc| lc.map(|s| s.to_uppercase()));
    let m = module![make::<String>().from(upper)];
    let got = Injector::new()
        .run(&m, (), |s: &String| s.clone())
        .expect("nothing fails");
    assert_eq!(got, "A");
    assert_eq!(journal.take(), ["open a", "close a"]);
}

#[test]
#[ignore = "defect: a panic in the function given to Lifecycle::map drops the release without running it"]
fn a_panic_in_the_mapping_function_releases_what_was_acquired() {
    let journal = Journal::new();
    let release = journal.clone();
    let lifecycle = Lifecycle::new("f".to_string(), move || release.write("close f"));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        lifecycle.map(|_| -> i32 { panic!("mapping failed") })
    }));
    assert!(outcome.is_err(), "the panic was swallowed");
    assert_eq!(journal.take(), ["close f"]);
}

/// The method forms of the combinators.
#[test]
fn combinator_methods() {
    let f = replication()
        .annotate_arg(0, "primary")
        .annotate_type::<PgRepo>("replica")
        .map(|r| format!("{}>{}", r.primary.dsn, r.replica.dsn))
        .map2(Functoid::of(|l: &Logger| l.prefix.clone()), |s, prefix| {
            format!("{prefix}{s}")
        });
    let want = [
        DIKey::named::<PgRepo>("primary"),
        DIKey::named::<PgRepo>("replica"),
        DIKey::of::<Logger>(),
    ];
    assert_eq!(f.dependencies(), want);
    let m = module![primary_and_replica(), repository_and_logger("unused", "p:")];
    assert_eq!(run(&m, f), "p:a>b");
    assert_eq!(defects(Functoid::pure(1).annotate_type::<String>("x")), 1);
}
