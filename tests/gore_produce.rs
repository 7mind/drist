//! Provisioning, release, locators and runs, ported from Gore's `produce_test.go`.
//!
//! Not ported: `TestNilComponents` (a component is never null in Rust) and
//! `TestContextOfProvisioning` (there is no context; cancellation is dropping the future of
//! `produce_async`, tested in `async_produce.rs`).

#[macro_use]
mod support;
#[path = "support/gore_provisioning.rs"]
mod gore;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};

use drist::{
    Binding, Choice, DIKey, Error, Functoid, Injector, Lifecycle, LookupError, Module,
    ProvisioningFailure, ReleaseFailure, Roots, Set, StepKind, make, many, modify, module,
};
use gore::*;
use support::{Journal, Repo};

const BOOM: Boom = Boom("boom");

// ---- producing and reading ----

#[test]
fn produce() {
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let module = module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(move |dsn: &Dsn| {
                counter.fetch_add(1, Ordering::SeqCst);
                new_pg_repo(dsn)
            }),
        make::<Dsn>().from_value(Dsn("pg".to_string())),
        make::<Logger>().named("root").from_value(Logger {
            prefix: "log".to_string()
        }),
        make::<Service>().from(new_service).annotate_arg(1, "root"),
        make::<i32>().from(|| -> i32 { panic!("a component that no root needs was made") }),
    ];
    let injector = Injector::new();
    let locator = must_produce(&injector, &module, Repo::Prod, Roots::of::<Service>());
    let service = locator.get::<Service>().expect("a root");
    let repo = locator
        .get::<dyn Repository>()
        .expect("a dependency of the root");
    assert!(Arc::ptr_eq(&service.repo, &repo));
    assert_eq!(service.repo.get(7), "pg/7");
    assert_eq!(service.log.prefix, "log");
    assert_eq!(made.load(Ordering::SeqCst), 1);
    let logger = locator
        .get_named::<Logger>("root")
        .expect("named component");
    assert!(Arc::ptr_eq(&logger, &service.log));
    assert_eq!(
        locator.find::<Dsn>().as_deref(),
        Some(&Dsn("pg".to_string()))
    );
    assert!(locator.has(&DIKey::of::<Dsn>()));
    assert_eq!(
        locator.keys(),
        [
            DIKey::of::<Dsn>(),
            DIKey::of::<dyn Repository>(),
            DIKey::named::<Logger>("root"),
            DIKey::of::<Service>()
        ]
    );
    assert_eq!(locator.plan().steps().len(), 4);
    // what no root needed does not exist
    assert_eq!(
        locator.get::<i32>().err(),
        Some(LookupError::NoInstance(DIKey::of::<i32>()))
    );
    // the unnamed key is another key
    assert_eq!(
        locator.get::<Logger>().err(),
        Some(LookupError::NoInstance(DIKey::of::<Logger>()))
    );

    // every execution of a plan makes its own components
    let plan = locator.plan().clone();
    let again = injector.produce(&plan).expect("a second execution");
    assert!(!Arc::ptr_eq(
        &again.get::<Service>().expect("a root"),
        &service
    ));
    assert_eq!(made.load(Ordering::SeqCst), 2);
    locator.close().expect("nothing to release");
    // closing one locator does not affect another
    assert_eq!(again.get::<Service>().expect("a root").repo.get(1), "pg/1");
    // a component held after its locator was closed stays usable
    assert_eq!(service.repo.get(2), "pg/2");
}

#[test]
fn sets_and_modifications_are_produced() {
    let module = module![
        many::<String>()
            .named("set")
            .add_value("a".to_string())
            .add_value("b".to_string())
            .tagged(Repo::Prod)
            .add_value("c".to_string())
            .tagged(Repo::Dummy)
            .add(Functoid::of(|k: &String| format!("<{k}>")).annotate_arg(0, "k")),
        many::<String>().named("empty"),
        make::<String>().named("k").from_value("k".to_string()),
        modify::<String>()
            .named("k")
            .by(|s: &String| format!("{s}1")),
        modify::<String>()
            .named("k")
            .tagged(Repo::Prod)
            .by(
                Functoid::of(|s: &String, extra: &String| format!("{s}{extra}"))
                    .annotate_arg(1, "extra")
            ),
        modify::<String>()
            .named("k")
            .tagged(Repo::Dummy)
            .by(|s: &String| format!("{s}X")),
        modify::<String>()
            .named("k")
            .by(|s: &String| -> Result<String, Boom> { Ok(format!("{s}3")) }),
        make::<String>().named("extra").from_value("2".to_string()),
    ];
    let locator = must_produce(
        &Injector::new(),
        &module,
        Repo::Prod,
        Roots::named::<Set<String>>("set").and_named::<Set<String>>("empty"),
    );
    let set = locator.get_named::<Set<String>>("set").expect("a root");
    // the elements in the order of their definition; the element sees the modified component
    let texts: Vec<&str> = set.iter().map(|s| s.as_str()).collect();
    assert_eq!(texts, ["a", "b", "<k123>"]);
    let empty = locator.get_named::<Set<String>>("empty").expect("a root");
    assert!(empty.is_empty());
    assert_eq!(
        locator.get_named::<String>("k").expect("made").as_str(),
        "k123"
    );
}

// ---- releasing ----

#[test]
fn resources_are_released_in_reverse_order() {
    let j = Journal::new();
    let (je, jw) = (j.clone(), j.clone());
    let module = module![
        res(&j, "a", &[]),
        res(&j, "b", &["a"]),
        res(&j, "c", &[]),
        make::<String>().named("plain").from_value("p".to_string()),
        many::<String>().named("set").add(move || {
            je.write("open e");
            let je = je.clone();
            Lifecycle::new("e".to_string(), move || -> Result<(), Boom> {
                je.write("close e");
                Ok(())
            })
        }),
        make::<String>()
            .named("root")
            .from(String::new)
            .add_dependency_named::<String>("c")
            .add_dependency_named::<String>("b")
            .add_dependency_named::<Set<String>>("set")
            .add_dependency_named::<String>("plain"),
        modify::<String>().named("b").by(move |s: &String| {
            jw.write("wrap b");
            let jw = jw.clone();
            Lifecycle::new(format!("{s}'"), move || jw.write("unwrap b"))
        }),
        res(&j, "unused", &[]),
    ];
    let locator = must_produce(
        &Injector::new(),
        &module,
        (),
        Roots::named::<String>("root"),
    );
    assert_eq!(j.take(), ["open a", "open b", "wrap b", "open c", "open e"]);
    locator.close().expect("the releases succeed");
    assert_eq!(
        j.take(),
        ["close e", "close c", "unwrap b", "close b", "close a"]
    );
}

#[test]
fn every_release_runs_and_failures_are_reported() {
    let j = Journal::new();
    let (jf, jp) = (j.clone(), j.clone());
    let module = module![
        res(&j, "first", &[]),
        make::<String>().named("fails").from_resource(
            || "fails".to_string(),
            move |_: &String| -> Result<(), Boom> {
                jf.write("close fails");
                Err(BOOM)
            }
        ),
        make::<String>().named("panics").from_resource(
            || "panics".to_string(),
            move |_: &String| -> () {
                jp.write("close panics");
                panic!("bang")
            }
        ),
        res(&j, "last", &[]),
        make::<i32>()
            .from(|| 0)
            .add_dependency_named::<String>("first")
            .add_dependency_named::<String>("fails")
            .add_dependency_named::<String>("panics")
            .add_dependency_named::<String>("last"),
    ];
    let locator = must_produce(&Injector::new(), &module, (), Roots::of::<i32>());
    j.take();
    let errors = locator.close().expect_err("two releases fail");
    assert_eq!(
        j.take(),
        ["close last", "close panics", "close fails", "close first"]
    );
    assert_eq!(errors.0.len(), 2, "{errors}");
    assert_eq!(errors.0[0].key, s("panics"));
    assert_eq!(panic_message(&errors.0[0].failure).as_deref(), Some("bang"));
    assert!(
        release_failed_with(&errors.0[1], &s("fails"), BOOM),
        "{errors}"
    );
}

// ---- failures ----

/// The module of the failure tests: `fail` comes after `a` and `b` and before `c`.
fn around_a_failure(j: &Journal, failing: impl drist::IntoBindings) -> Module {
    module![
        res(j, "a", &[]),
        res(j, "b", &["a"]),
        failing,
        res(j, "c", &["fail"]),
        make::<i32>()
            .from(|| 0)
            .add_dependency_named::<String>("b")
            .add_dependency_named::<String>("c"),
    ]
}

#[test]
fn a_failed_constructor_releases_what_was_acquired() {
    let j = Journal::new();
    let injector = Injector::new();

    // an error
    let jt = j.clone();
    let at = line!() + 1;
    let by_error = make::<String>()
        .named("fail")
        .from(move || -> Result<String, Boom> {
            jt.write("try");
            Err(BOOM)
        });
    let plan = injector
        .plan(
            &around_a_failure(&j, by_error.clone()),
            (),
            Roots::of::<i32>(),
        )
        .expect("a plan");
    let error = injector.produce(&plan).expect_err("the constructor fails");
    match &error.failure {
        ProvisioningFailure::Constructor {
            key,
            binding,
            cause,
        } => {
            assert_eq!(key, &s("fail"));
            assert_eq!(binding.origin().line(), at);
            assert!(is_boom(cause, BOOM), "{cause}");
        }
        other => panic!("{other:?}"),
    }
    assert!(error.cleanup.is_empty());
    assert_eq!(j.take(), ["open a", "open b", "try", "close b", "close a"]);

    // a panic continues, after the cleanup
    let by_panic = make::<String>()
        .named("fail")
        .from(|| -> String { panic!("bad {}", 7) });
    let plan = injector
        .plan(&around_a_failure(&j, by_panic), (), Roots::of::<i32>())
        .expect("a plan");
    let payload = catch_unwind(AssertUnwindSafe(|| injector.produce(&plan)))
        .expect_err("the panic continues");
    assert_eq!(payload_text(&*payload), "bad 7");
    assert_eq!(j.take(), ["open a", "open b", "close b", "close a"]);

    // a failing cleanup is reported next to the failure
    let ja = j.clone();
    let leaky = make::<String>().named("a").from(move || {
        let ja = ja.clone();
        Lifecycle::new("a".to_string(), move || -> Result<(), Boom> {
            ja.write("close a");
            Err(Boom("leak"))
        })
    });
    let module = module![
        leaky,
        res(&j, "b", &["a"]),
        by_error,
        res(&j, "c", &["fail"]),
        make::<i32>()
            .from(|| 0)
            .add_dependency_named::<String>("b")
            .add_dependency_named::<String>("c"),
    ];
    let plan = injector
        .plan(&module, (), Roots::of::<i32>())
        .expect("a plan");
    let error = injector.produce(&plan).expect_err("the constructor fails");
    assert!(
        matches!(&error.failure, ProvisioningFailure::Constructor { cause, .. } if is_boom(cause, BOOM)),
        "{error}"
    );
    assert_eq!(error.cleanup.len(), 1, "{error}");
    assert!(release_failed_with(
        &error.cleanup[0],
        &s("a"),
        Boom("leak")
    ));
    assert_eq!(j.take(), ["open b", "try", "close b", "close a"]);
}

/// Go ends the goroutine of a constructor with `runtime.Goexit`; in Rust the nearest thing is a
/// panic that ends the thread: provisioning does not return, and nothing leaks.
#[test]
fn a_constructor_that_ends_the_thread_leaks_nothing() {
    let j = Journal::new();
    let module = module![
        res(&j, "a", &[]),
        res(&j, "b", &["a"]),
        make::<i32>()
            .from(|| -> i32 { panic!("the thread ends") })
            .add_dependency_named::<String>("b"),
    ];
    let plan = Injector::new()
        .plan(&module, (), Roots::of::<i32>())
        .expect("a plan");
    let joined = std::thread::spawn(move || {
        let _ = Injector::new().produce(&plan);
        "provisioning returned although the thread was ended"
    })
    .join();
    assert!(joined.is_err());
    assert_eq!(j.take(), ["open a", "open b", "close b", "close a"]);
}

// ---- parent locators ----

#[test]
fn inherit() {
    let j = Journal::new();
    let base = module![
        res(&j, "shared", &[]),
        make::<Logger>().from_value(Logger {
            prefix: "base".to_string()
        }),
    ];
    let parent = must_produce(
        &Injector::new(),
        &base,
        (),
        Roots::named::<String>("shared").and::<Logger>(),
    );

    let app = module![
        res(&j, "own", &["shared"]),
        make::<String>()
            .named("root")
            .from(|own: &String, logger: &Logger| format!("{own}/{}", logger.prefix))
            .annotate_arg(0, "own"),
    ];
    // without the parent the keys are missing, and that is known at planning
    let issues = plan_issues(&app, (), Roots::named::<String>("root"));
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert_eq!(issues[0].kind, drist::IssueKind::MissingBinding);

    let injector = Injector::inherit(&parent);
    let plan = injector
        .plan(&app, (), Roots::named::<String>("root"))
        .expect("the parent has what is missing");
    assert_eq!(plan.imports(), [s("shared"), DIKey::of::<Logger>()]);
    let child = injector.produce(&plan).expect("the child");
    assert_eq!(
        child.get_named::<String>("root").expect("a root").as_str(),
        "own/base"
    );
    // the child answers for what its parent has; it made only its own
    assert_eq!(
        child
            .get_named::<String>("shared")
            .expect("a component of the parent through the child")
            .as_str(),
        "shared"
    );
    assert_eq!(child.keys(), [s("own"), s("root")]);
    // a second child of the same parent is independent of the first
    let sibling = injector.produce(&plan).expect("a sibling");
    j.take();
    child.close().expect("nothing fails");
    assert_eq!(j.take(), ["close own"]);
    assert_eq!(
        sibling
            .get_named::<String>("own")
            .expect("its own")
            .as_str(),
        "own"
    );
    // a binding of the module shadows the parent
    let shadow = must_produce(
        &injector,
        &module![
            app.clone(),
            make::<String>()
                .named("shared")
                .from_value("local".to_string())
        ],
        (),
        Roots::named::<String>("shared"),
    );
    assert_eq!(
        shadow
            .get_named::<String>("shared")
            .expect("a root")
            .as_str(),
        "local"
    );
    assert!(shadow.plan().imports().is_empty());
    // a grandchild sees both
    let grand = must_produce(
        &Injector::inherit(&sibling),
        &module![
            make::<usize>()
                .from(|a: &String, b: &String| a.len() + b.len())
                .annotate_arg(0, "own")
                .annotate_arg(1, "shared")
        ],
        (),
        Roots::of::<usize>(),
    );
    assert_eq!(*grand.get::<usize>().expect("a root"), "ownshared".len());

    // a plan cannot be produced where its imports are not available
    let error = Injector::new().produce(&plan).expect_err("no parent");
    assert!(
        matches!(&error.failure, ProvisioningFailure::MissingImport { key } if *key == s("shared")),
        "{error}"
    );
    // nor under a parent that is closed
    grand.close().expect("nothing to release");
    sibling.close().expect("nothing fails");
    shadow.close().expect("nothing fails");
    parent.close().expect("nothing fails");
    j.take();
    let error = injector.produce(&plan).expect_err("the parent is closed");
    assert!(
        matches!(error.failure, ProvisioningFailure::ParentClosed),
        "{error}"
    );
    assert!(j.take().is_empty());
}

// ---- run ----

fn run_module(j: &Journal) -> Module {
    let jw = j.clone();
    module![
        res(j, "a", &[]),
        res(j, "b", &["a"]),
        make::<Logger>().from_value(Logger {
            prefix: "L".to_string()
        }),
        make::<String>().named("watch").from_resource(
            || "w".to_string(),
            move |_: &String| jw.write("close watch")
        ),
        make::<i32>().from(|| -> i32 { panic!("not a root") }),
    ]
}

#[test]
fn run() {
    let j = Journal::new();
    let module = run_module(&j);
    let injector = Injector::new();

    // the parameters are the roots; what the function returns comes back
    let jr = j.clone();
    let function = Functoid::of(move |b: &String, watch: &String, log: &Logger| {
        jr.write(format!("run {b} {watch} {}", log.prefix));
        Err::<(), Boom>(BOOM)
    })
    .annotate_arg(0, "b")
    .annotate_arg(1, "watch");
    let result = injector.run(&module, (), function);
    assert!(matches!(result, Ok(Err(BOOM))), "{result:?}");
    assert_eq!(
        j.take(),
        [
            "open a",
            "open b",
            "run b w L",
            "close watch",
            "close b",
            "close a"
        ]
    );

    // a function without a result; a release that fails
    let leaky = module![make::<String>().named("x").from_resource(
        || "x".to_string(),
        |_: &String| -> Result<(), Boom> { Err(BOOM) }
    )];
    let jr = j.clone();
    let result = injector.run(
        &leaky,
        (),
        Functoid::of(move |x: &String| jr.write(format!("run {x}"))).annotate_arg(0, "x"),
    );
    match result {
        Err(Error::Release(errors)) => {
            assert_eq!(errors.0.len(), 1);
            assert!(release_failed_with(&errors.0[0], &s("x"), BOOM));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(j.take(), ["run x"]);

    // a panic of the function passes through, after the components were released
    let payload = catch_unwind(AssertUnwindSafe(|| {
        injector.run(
            &module,
            (),
            Functoid::of(|_: &String, _: &String, _: &Logger| -> () { panic!("stop") })
                .annotate_arg(0, "b")
                .annotate_arg(1, "watch"),
        )
    }))
    .expect_err("the panic passes through");
    assert_eq!(payload_text(&*payload), "stop");
    let lines = j.take();
    assert!(
        lines.ends_with(&["close b".to_string(), "close a".to_string()]),
        "{lines:?}"
    );

    // failures before the function runs
    let missing = injector.run(&module, (), |_: &f64| ());
    assert!(matches!(missing, Err(Error::Planning(_))), "{missing:?}");
    let failing = module![make::<i32>().from(|| Err::<i32, Boom>(BOOM))];
    let failed = injector.run(&failing, (), |_: &i32| -> () { panic!("ran") });
    assert!(matches!(failed, Err(Error::Provisioning(_))), "{failed:?}");
}

// ---- concurrency ----

const THREADS: usize = 16;
const ROUNDS: usize = 50;

#[test]
fn concurrent_use() {
    let j = Journal::new();
    let module = module![
        res(&j, "a", &[]),
        res(&j, "b", &["a"]),
        make::<Service>().from(new_service),
        make::<dyn Repository>().from_value(PgRepo { dsn: String::new() }),
        make::<Logger>().from_value(Logger {
            prefix: String::new()
        }),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::named::<String>("b").and::<Service>())
        .expect("a plan");
    let shared = injector.produce(&plan).expect("a locator");
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    // one plan, many executions, at once
                    let locator = injector.produce(&plan).expect("a locator");
                    locator.get::<Service>().expect("a root");
                    // many readers of one locator, at once
                    shared.get_named::<String>("b").expect("a root");
                    locator.close().expect("nothing fails");
                    // planning the same module at once
                    injector
                        .plan(&module, (), Roots::named::<String>("b"))
                        .expect("a plan");
                }
            });
        }
    });
    shared.close().expect("nothing fails");
    let lines = j.lines();
    let opened = lines.iter().filter(|l| l.starts_with("open ")).count();
    let closed = lines.iter().filter(|l| l.starts_with("close ")).count();
    assert_eq!(opened, closed);
    assert_eq!(opened, 2 * (THREADS * ROUNDS + 1));
}

// ---- the gate: a failure injected at every operation ----

const CORPUS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/corpus/distage-1.2.25.txt.gz"
);
/// The number of models of the corpus the gate takes: all of them. Gore generates 400 larger
/// ones.
const GATE_MODELS: usize = 4000;
/// What the corpus yields at least: 4312 plans and 15496 injected failures.
const GATE_PLANS: usize = 4000;
const GATE_FAILURES: usize = 15000;
const INJECTED: Boom = Boom("injected failure");
const INJECTED_RELEASE: Boom = Boom("injected release failure");
const INJECTED_PANIC: &str = "injected panic";

/// The axes of the corpus.
mod axes {
    axis_by_hand!(X0, "x0", [V0 = "v0", V1 = "v1", V2 = "v2"]);
    axis_by_hand!(X1, "x1", [V0 = "v0", V1 = "v1", V2 = "v2"]);
    axis_by_hand!(X2, "x2", [V0 = "v0", V1 = "v1", V2 = "v2"]);
    axis_by_hand!(X3, "x3", [V0 = "v0", V1 = "v1", V2 = "v2"]);
}
use axes::{X0, X1, X2, X3};

fn choice(axis: &str, value: &str) -> Choice {
    let index = match value {
        "v0" => 0,
        "v1" => 1,
        "v2" => 2,
        other => panic!("the corpus has the choice {other}"),
    };
    fn pick<A: drist::Axis>(choices: [A; 3], index: usize) -> Choice {
        Choice::of(choices[index])
    }
    match axis {
        "x0" => pick([X0::V0, X0::V1, X0::V2], index),
        "x1" => pick([X1::V0, X1::V1, X1::V2], index),
        "x2" => pick([X2::V0, X2::V1, X2::V2], index),
        "x3" => pick([X3::V0, X3::V1, X3::V2], index),
        other => panic!("the corpus has the axis {other}"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindKind {
    Plain,
    Mutator,
    SetElement,
}

struct Bind {
    id: String,
    kind: BindKind,
    key: String,
    tags: Vec<(String, String)>,
    deps: Vec<String>,
}

#[derive(Default)]
struct Model {
    sets: Vec<String>,
    binds: Vec<Bind>,
    roots: Vec<String>,
}

impl Model {
    /// The axes of the model with the choices its bindings mention.
    fn axes(&self) -> BTreeMap<String, Vec<String>> {
        let mut axes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for bind in &self.binds {
            for (axis, value) in &bind.tags {
                let values = axes.entry(axis.clone()).or_default();
                if !values.contains(value) {
                    values.push(value.clone());
                }
            }
        }
        axes
    }

    /// Every complete activation of the axes of the model.
    fn activations(&self) -> Vec<Vec<Choice>> {
        let mut out: Vec<Vec<Choice>> = vec![Vec::new()];
        for (axis, values) in self.axes() {
            let mut next = Vec::new();
            for partial in &out {
                for value in &values {
                    let mut longer = partial.clone();
                    longer.push(choice(&axis, value));
                    next.push(longer);
                }
            }
            out = next;
        }
        out
    }
}

fn list(field: &str) -> Vec<String> {
    if field == "-" {
        Vec::new()
    } else {
        field.split(',').map(str::to_string).collect()
    }
}

fn tags(field: &str) -> Vec<(String, String)> {
    list(field)
        .iter()
        .map(|point| {
            let (axis, value) = point.split_once(':').expect("a point is axis:value");
            (axis.to_string(), value.to_string())
        })
        .collect()
}

fn read_models(limit: usize) -> Vec<Model> {
    let file = File::open(CORPUS).expect("the corpus is there");
    let reader = BufReader::new(flate2::read::GzDecoder::new(file));
    let mut models = Vec::new();
    let mut current: Option<Model> = None;
    for line in reader.lines() {
        let line = line.expect("the corpus is readable");
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "MODEL" => current = Some(Model::default()),
            "END" => {
                models.push(current.take().expect("END closes a model"));
                if models.len() == limit {
                    break;
                }
            }
            "SET" => current
                .as_mut()
                .expect("inside a model")
                .sets
                .push(fields[1].to_string()),
            "BIND" | "MUT" => current.as_mut().expect("inside a model").binds.push(Bind {
                id: fields[1].to_string(),
                kind: if fields[0] == "BIND" {
                    BindKind::Plain
                } else {
                    BindKind::Mutator
                },
                key: fields[2].to_string(),
                tags: tags(fields[3]),
                deps: list(fields[4]),
            }),
            "SETEL" => current.as_mut().expect("inside a model").binds.push(Bind {
                id: fields[1].to_string(),
                kind: BindKind::SetElement,
                key: fields[3].to_string(),
                tags: tags(fields[4]),
                deps: list(fields[5]),
            }),
            "ROOTS" => current.as_mut().expect("inside a model").roots = list(fields[1]),
            _ => {}
        }
    }
    models
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FailureMode {
    None,
    Error,
    Panic,
}

/// Drives the providers of a module built from a model: it numbers their invocations, makes one
/// of them fail, and records acquisitions and releases.
#[derive(Default)]
struct Rig {
    state: Mutex<RigState>,
}

#[derive(Default)]
struct RigState {
    ops: usize,
    fail_at: Option<usize>,
    mode: Option<FailureMode>,
    fail_release: Option<String>,
    events: Vec<String>,
}

impl Rig {
    fn start(&self, fail_at: Option<usize>, mode: FailureMode, fail_release: Option<String>) {
        let mut state = self.state.lock().expect("not poisoned");
        *state = RigState {
            ops: 0,
            fail_at,
            mode: Some(mode),
            fail_release,
            events: Vec::new(),
        };
    }

    /// What every provider calls when it runs.
    fn op(&self, id: &str) -> Result<(), Boom> {
        let failure = {
            let mut state = self.state.lock().expect("not poisoned");
            let n = state.ops;
            state.ops += 1;
            if state.fail_at == Some(n) {
                state.mode
            } else {
                state.events.push(format!("acq {id}"));
                None
            }
        };
        match failure {
            Some(FailureMode::Error) => Err(INJECTED),
            Some(FailureMode::Panic) => panic!("{INJECTED_PANIC}"),
            _ => Ok(()),
        }
    }

    fn release(&self, id: &str) -> Result<(), Boom> {
        let mut state = self.state.lock().expect("not poisoned");
        state.events.push(format!("rel {id}"));
        if state.fail_release.as_deref() == Some(id) {
            Err(INJECTED_RELEASE)
        } else {
            Ok(())
        }
    }

    fn ops(&self) -> usize {
        self.state.lock().expect("not poisoned").ops
    }

    fn take_events(&self) -> Vec<String> {
        std::mem::take(&mut self.state.lock().expect("not poisoned").events)
    }

    fn set_fail_release(&self, id: Option<String>) {
        self.state.lock().expect("not poisoned").fail_release = id;
    }
}

/// Decides, from the id alone, whether a provider of the rig acquires something.
fn holds_resource(id: &str) -> bool {
    id.chars().map(|c| c as u32).sum::<u32>() % 3 != 0
}

fn resources_of(ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| holds_resource(id))
        .cloned()
        .collect()
}

fn reversed(ids: &[String]) -> Vec<String> {
    ids.iter().rev().cloned().collect()
}

/// The module of a model whose providers the rig drives, with the id of every binding. The
/// component of a key is the id of its binding followed by the ids of its modifications.
fn rig_module(model: &Model, rig: &Arc<Rig>) -> (Module, Vec<(Binding, String)>) {
    let key = |name: &str| {
        if model.sets.iter().any(|s| s == name) {
            DIKey::named::<Set<String>>(name)
        } else {
            s(name)
        }
    };
    let mut module = Module::new();
    for set in &model.sets {
        module = module.with(many::<String>().named(set.as_str()));
    }
    let mut ids = Vec::new();
    for bind in &model.binds {
        let id = bind.id.clone();
        let choices: Vec<Choice> = bind.tags.iter().map(|(a, v)| choice(a, v)).collect();
        let deps: Vec<DIKey> = bind.deps.iter().map(|d| key(d)).collect();
        let (rig_a, id_a) = (Arc::clone(rig), id.clone());
        let part = match (bind.kind, holds_resource(&id)) {
            (BindKind::Mutator, true) => {
                let f = Functoid::of(move |s: &String| -> Result<Lifecycle<String>, Boom> {
                    rig_a.op(&id_a)?;
                    let (rig, id) = (Arc::clone(&rig_a), id_a.clone());
                    Ok(Lifecycle::new(format!("{s}+{id_a}"), move || {
                        rig.release(&id)
                    }))
                });
                let f = with_deps(f, &deps);
                module![
                    modify::<String>()
                        .named(bind.key.as_str())
                        .tagged(choices)
                        .by(f)
                ]
            }
            (BindKind::Mutator, false) => {
                let f = Functoid::of(move |s: &String| -> Result<String, Boom> {
                    rig_a.op(&id_a)?;
                    Ok(format!("{s}+{id_a}"))
                });
                let f = with_deps(f, &deps);
                module![
                    modify::<String>()
                        .named(bind.key.as_str())
                        .tagged(choices)
                        .by(f)
                ]
            }
            (kind, true) => {
                let f = Functoid::of(move || -> Result<Lifecycle<String>, Boom> {
                    rig_a.op(&id_a)?;
                    let (rig, id) = (Arc::clone(&rig_a), id_a.clone());
                    Ok(Lifecycle::new(id_a.clone(), move || rig.release(&id)))
                });
                let f = with_deps(f, &deps);
                if kind == BindKind::Plain {
                    module![
                        make::<String>()
                            .named(bind.key.as_str())
                            .tagged(choices)
                            .from(f)
                    ]
                } else {
                    module![
                        many::<String>()
                            .named(bind.key.as_str())
                            .add(f)
                            .tagged(choices)
                    ]
                }
            }
            (kind, false) => {
                let f = Functoid::of(move || -> Result<String, Boom> {
                    rig_a.op(&id_a)?;
                    Ok(id_a.clone())
                });
                let f = with_deps(f, &deps);
                if kind == BindKind::Plain {
                    module![
                        make::<String>()
                            .named(bind.key.as_str())
                            .tagged(choices)
                            .from(f)
                    ]
                } else {
                    module![
                        many::<String>()
                            .named(bind.key.as_str())
                            .add(f)
                            .tagged(choices)
                    ]
                }
            }
        };
        let own = part
            .bindings()
            .last()
            .expect("a definition has a binding")
            .clone();
        ids.push((own, id));
        module = module.with(&part);
    }
    (module, ids)
}

/// The functoid with further dependencies on the given keys of a model.
fn with_deps<R: 'static>(functoid: Functoid<R>, deps: &[DIKey]) -> Functoid<R> {
    deps.iter().fold(functoid, |f, key| match key.name() {
        Some(name) if key.is::<Set<String>>() => f.add_dependency_named::<Set<String>>(name),
        Some(name) => f.add_dependency_named::<String>(name),
        None => unreachable!("invariant: every key of a model is named"),
    })
}

fn id_of(ids: &[(Binding, String)], binding: &Binding) -> String {
    ids.iter()
        .find(|(b, _)| b == binding)
        .map(|(_, id)| id.clone())
        .unwrap_or_else(|| panic!("a binding of the plan that the model does not have: {binding}"))
}

/// Separates the acquisitions from the releases, which must all come after them.
fn split_events(events: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut acquired, mut released) = (Vec::new(), Vec::new());
    for event in events {
        let (what, id) = event.split_at(4);
        match what {
            "acq " if released.is_empty() => acquired.push(id.to_string()),
            "rel " => released.push(id.to_string()),
            _ => panic!("an acquisition after a release: {events:?}"),
        }
    }
    (acquired, released)
}

/// Keeps the panics that the gate injects off the output; every other panic is reported as
/// usual.
fn quiet_injected_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if payload_text(info.payload()) != INJECTED_PANIC {
                default(info);
            }
        }));
    });
}

/// A small deterministic generator, for the choice of the release that fails.
struct XorShift(u64);

impl XorShift {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

/// The gate of provisioning. For modules of the corpus and every complete activation under
/// which they can be planned, every invocation of a provider is made to fail in turn, by an
/// error and by a panic. Each time everything that was acquired before the failure, and nothing
/// else, must be released, in the reverse order of acquisition, and nothing may run after the
/// failure. The same is checked for closing a locator, with a release that fails.
#[test]
fn failure_at_every_operation() {
    quiet_injected_panics();
    let mut random = XorShift(5);
    let injector = Injector::new();
    let (mut plans, mut failures, mut with_release) = (0, 0, 0);
    for (i, model) in read_models(GATE_MODELS).iter().enumerate() {
        let rig = Arc::new(Rig::default());
        let (module, ids) = rig_module(model, &rig);
        let key = |name: &String| {
            if model.sets.contains(name) {
                DIKey::named::<Set<String>>(name.as_str())
            } else {
                s(name)
            }
        };
        let roots = Roots::keys_of(model.roots.iter().map(key));
        for activation in model.activations() {
            let Ok(plan) = injector.plan(&module, activation.clone(), roots.clone()) else {
                continue; // not every model can be planned under every activation
            };
            plans += 1;
            let at = |what: &str| format!("model {i} under {activation:?}: {what}");

            // no failure: what the plan says is what is made, in its order
            rig.start(None, FailureMode::None, None);
            let locator = injector
                .produce(&plan)
                .unwrap_or_else(|e| panic!("{}", at(&e.to_string())));
            let (all, released) = split_events(&rig.take_events());
            assert!(released.is_empty(), "{}", at("released before close"));
            let mut planned = Vec::new();
            for step in plan.steps() {
                let want: Vec<String> = step
                    .binding()
                    .into_iter()
                    .chain(step.modifications())
                    .chain(step.elements())
                    .map(|b| id_of(&ids, b))
                    .collect();
                planned.extend(want.iter().cloned());
                let name = step.key().name().expect("every key of a model is named");
                match step.kind() {
                    StepKind::Set => {
                        let set = locator.get_named::<Set<String>>(name).expect("made");
                        let got: Vec<&str> = set.iter().map(|e| e.as_str()).collect();
                        assert_eq!(got.join("+"), want.join("+"), "{}", at("a set"));
                    }
                    StepKind::Make => {
                        let made = locator.get_named::<String>(name).expect("made");
                        assert_eq!(*made, want.join("+"), "{}", at("a component"));
                    }
                    other => panic!("{}", at(&format!("a step {other}"))),
                }
            }
            assert_eq!(
                all,
                planned,
                "{}",
                at("what ran is not what the plan lists")
            );
            let total = rig.ops();
            let held = resources_of(&all);
            let fail_release = if held.is_empty() {
                None
            } else {
                with_release += 1;
                Some(held[random.below(held.len())].clone())
            };
            rig.set_fail_release(fail_release.clone());
            let closed = locator.close();
            let expected: Vec<String> = reversed(&held)
                .iter()
                .map(|id| format!("rel {id}"))
                .collect();
            assert_eq!(rig.take_events(), expected, "{}", at("close"));
            let reported = closed
                .err()
                .is_some_and(|errors| errors.0.iter().any(|e| matches!(&e.failure, ReleaseFailure::Failed(c) if is_boom(c, INJECTED_RELEASE))));
            assert_eq!(
                fail_release.is_some(),
                reported,
                "{}",
                at("the failure of a release")
            );

            // a failure at every operation
            for fail_at in 0..total {
                for mode in [FailureMode::Error, FailureMode::Panic] {
                    failures += 1;
                    rig.start(Some(fail_at), mode, fail_release.clone());
                    let at = |what: &str| {
                        format!(
                            "model {i} under {activation:?}, failure at {fail_at} by {mode:?}: {what}"
                        )
                    };
                    let outcome = catch_unwind(AssertUnwindSafe(|| injector.produce(&plan)));
                    let cleanup_failed = match (mode, outcome) {
                        (FailureMode::Error, Ok(Err(error))) => {
                            assert!(
                                matches!(&error.failure, ProvisioningFailure::Constructor { cause, .. } if is_boom(cause, INJECTED)),
                                "{}",
                                at(&error.to_string())
                            );
                            Some(
                                error
                                    .cleanup
                                    .iter()
                                    .any(|e| release_failed_with(e, &e.key, INJECTED_RELEASE)),
                            )
                        }
                        (FailureMode::Panic, Err(payload)) => {
                            assert_eq!(
                                payload_text(&*payload),
                                INJECTED_PANIC,
                                "{}",
                                at("the panic")
                            );
                            None
                        }
                        (_, Ok(Ok(_))) => panic!("{}", at("provisioning succeeded")),
                        (_, Ok(Err(error))) => panic!("{}", at(&error.to_string())),
                        (_, Err(payload)) => panic!("{}", at(&payload_text(&*payload))),
                    };
                    let (acquired, released) = split_events(&rig.take_events());
                    assert_eq!(acquired, all[..fail_at], "{}", at("what ran"));
                    assert_eq!(
                        released,
                        reversed(&resources_of(&acquired)),
                        "{}",
                        at("what was released")
                    );
                    assert_eq!(
                        rig.ops(),
                        fail_at + 1,
                        "{}",
                        at("operations after the failure")
                    );
                    if let Some(cleanup_failed) = cleanup_failed {
                        let failed_release =
                            released.iter().any(|id| Some(id) == fail_release.as_ref());
                        assert_eq!(
                            failed_release,
                            cleanup_failed,
                            "{}",
                            at("the failure of a release in the cleanup")
                        );
                    }
                }
            }
        }
    }
    println!(
        "{plans} plans, {failures} injected failures, {with_release} plans with a failing release"
    );
    assert!(
        plans >= GATE_PLANS && failures >= GATE_FAILURES,
        "the test lost its subject: {plans} plans, {failures} failures"
    );
}
