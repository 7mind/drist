//! Subcontexts, ported from Gore's `subcontext_test.go`, which transcribes upstream
//! `SubcontextTest` and adds what a run owns and shares, planning and definitions.
//!
//! Not ported from `TestSubcontextDefinitions`: an extractor of another type or that is no
//! function, a local dependency without a type, a bad tag and the zero `SubcontextDSL` are
//! compile errors or have no counterpart; a `context.Context` local dependency does not exist.
//! From `TestSubcontextRunFailures`: the zero `LocalValue`, a nil function and the zero
//! `Subcontext` have no counterpart.

#[macro_use]
mod support;
#[path = "support/gore_provisioning.rs"]
mod gore;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use drist::{
    Activation, Binding, DIKey, Error, Functoid, Injector, IssueKind, Lifecycle, Locator, Module,
    ProvisioningFailure, Roots, StepKind, Subcontext, SubcontextError, Verify, make,
    make_subcontext, module,
};
use gore::*;
use support::{Journal, Repo, World};

const BOOM: Boom = Boom("boom");

// ---- the fixtures of upstream SubcontextTest ----

struct GlobalServiceDependency;

impl GlobalServiceDependency {
    fn useless_const(&self) -> i32 {
        88
    }
}

struct GlobalService {
    dep: Arc<GlobalServiceDependency>,
}

fn new_global_service(dep: Arc<GlobalServiceDependency>) -> GlobalService {
    GlobalService { dep }
}

impl GlobalService {
    fn sum(&self, i: i32) -> i32 {
        i + 42 + self.dep.useless_const()
    }
}

trait LocalService: Send + Sync {
    fn local_sum(&self) -> i32;
}
interface_by_hand!(LocalService);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Arg(i32);

struct LocalServiceGood {
    main: Arc<GlobalService>,
    value: Arg,
}

fn new_local_service_good(main: Arc<GlobalService>, value: &Arg) -> LocalServiceGood {
    LocalServiceGood {
        main,
        value: *value,
    }
}

impl LocalService for LocalServiceGood {
    fn local_sum(&self) -> i32 {
        self.main.sum(self.value.0) + 99
    }
}

struct LocalServiceBad;

impl LocalService for LocalServiceBad {
    fn local_sum(&self) -> i32 {
        panic!("boom")
    }
}

struct LocalRecursive {
    value: Arg,
    me: Arc<Subcontext<i32>>,
}

impl LocalRecursive {
    fn local_sum(&self) -> Result<i32, Error> {
        if self.value.0 <= 0 {
            return Ok(0);
        }
        let inner = self.me.provide(Arg(self.value.0 - 1)).run(|v| *v)?;
        Ok(2 + inner)
    }
}

fn globals() -> Module {
    module![
        make::<GlobalServiceDependency>().from(|| GlobalServiceDependency),
        make::<GlobalService>().from(new_global_service),
    ]
}

fn local_sum(service: &dyn LocalService) -> i32 {
    service.local_sum()
}

/// The subcontext of a module, with the locator that holds it.
fn get_sub<T: ?Sized + Send + Sync + 'static>(
    module: &Module,
    activation: impl Into<Activation>,
    name: Option<&str>,
) -> (Arc<Subcontext<T>>, Locator) {
    let roots = match name {
        Some(name) => Roots::named::<Subcontext<T>>(name),
        None => Roots::of::<Subcontext<T>>(),
    };
    let locator = must_produce(&Injector::new(), module, activation, roots);
    let sub = match name {
        Some(name) => locator.get_named::<Subcontext<T>>(name),
        None => locator.get::<Subcontext<T>>(),
    }
    .expect("the root");
    (sub, locator)
}

fn verified(module: &Module, roots: Roots) {
    let report = Injector::new().verify(module, roots);
    assert!(report.ok(), "{report}");
}

// ---- transcribed from upstream SubcontextTest ----

/// "support local contexts"
#[test]
fn subcontext_local_contexts() {
    let module = module![
        globals(),
        // this will not be used or instantiated
        make::<dyn LocalService>()
            .from(|| -> LocalServiceBad { panic!("the binding of the outer module was used") }),
        make_subcontext::<i32>(module![
            make::<dyn LocalService>()
                .from(new_local_service_good)
                .annotate_arg(1, "x")
        ])
        .named("test")
        .extract_with(local_sum)
        .local_named::<Arg>("x"),
    ];
    let (local, context) = get_sub::<i32>(&module, (), Some("test"));
    context
        .get::<GlobalServiceDependency>()
        .expect("made with the locator");
    context
        .get::<GlobalService>()
        .expect("made with the locator");
    assert!(
        context.get::<dyn LocalService>().is_err(),
        "the local service must not be in the outer locator"
    );
    let out = local.provide_named("x", Arg(1)).run(|v| *v).expect("a run");
    assert_eq!(out, 230);
    verified(&module, Roots::named::<Subcontext<i32>>("test"));
}

/// "support incomplete dsl chains (good case, no externals)"
#[test]
fn subcontext_without_local_dependencies() {
    let module = module![
        globals(),
        make_subcontext::<i32>(module![
            make::<Arg>().from_value(Arg(2)),
            make::<dyn LocalService>().from(new_local_service_good),
        ])
        .named("test")
        .extract_with(local_sum),
    ];
    let (local, _context) = get_sub::<i32>(&module, (), Some("test"));
    assert_eq!(local.run(|v| *v).expect("a run"), 231);
}

/// "support self references"
#[test]
fn subcontext_self_reference() {
    let module = module![
        make_subcontext::<i32>(module![
            make::<LocalRecursive>().from(|value: &Arg, me: Arc<Subcontext<i32>>| {
                LocalRecursive { value: *value, me }
            }),
            make::<i32>().from(|r: &LocalRecursive| r.local_sum()),
        ])
        .local::<Arg>()
    ];
    let (local, _context) = get_sub::<i32>(&module, (), None);
    assert_eq!(local.provide(Arg(10)).run(|v| *v).expect("a run"), 20);
}

/// "support activations on subcontexts"
#[test]
fn subcontext_activations_on_subcontexts() {
    let module = module![
        globals(),
        make::<dyn LocalService>().from(new_local_service_good),
        make::<Arg>().from_value(Arg(1)),
        make_subcontext::<i32>(Module::new())
            .named("test")
            .tagged(Repo::Dummy)
            .extract_with(local_sum)
            // an extraneous dependency is ignored
            .local::<bool>(),
        make_subcontext::<i32>(Module::new())
            .named("test")
            .tagged(Repo::Prod)
            .extract_with(|s: &dyn LocalService| s.local_sum() - 2)
            .local::<bool>(),
    ];
    let (dummy, _d) = get_sub::<i32>(&module, Repo::Dummy, Some("test"));
    let (prod, _p) = get_sub::<i32>(&module, Repo::Prod, Some("test"));
    assert_eq!(dummy.run(|v| *v).expect("a run"), 230);
    assert_eq!(prod.run(|v| *v).expect("a run"), 228);
}

/// "support activations in subcontexts"
#[test]
fn subcontext_activations_in_subcontexts() {
    let module = module![
        globals(),
        make_subcontext::<i32>(module![
            make::<dyn LocalService>().from(new_local_service_good),
            make::<Arg>().tagged(Repo::Dummy).from_value(Arg(1)),
            make::<Arg>().tagged(Repo::Prod).from_value(Arg(-1)),
        ])
        .extract_with(local_sum),
    ];
    let (dummy, _d) = get_sub::<i32>(&module, Repo::Dummy, None);
    let (prod, _p) = get_sub::<i32>(&module, Repo::Prod, None);
    assert_eq!(dummy.run(|v| *v).expect("a run"), 230);
    assert_eq!(prod.run(|v| *v).expect("a run"), 228);
    // the choice is made where the surrounding module is planned: without it the subcontext
    // cannot be planned
    let issues = plan_issues(&module, (), Roots::of::<Subcontext<i32>>());
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::ConflictingBindings);
    assert_eq!(issues[0].key, DIKey::of::<Arg>());
    verified(&module, Roots::of::<Subcontext<i32>>());
}

/// "support value types in subcontexts"
#[test]
fn subcontext_value_types() {
    let module = module![
        globals(),
        make_subcontext::<i32>(module![
            make::<dyn LocalService>()
                .from(|main: Arc<GlobalService>, value: &i32| LocalServiceGood {
                    main,
                    value: Arg(*value)
                })
                .annotate_arg(1, "arg"),
            make::<i32>().from(local_sum),
        ])
        .local_named::<i32>("arg"),
    ];
    let (sub, _context) = get_sub::<i32>(&module, (), None);
    let plus = sub.provide_named("arg", 1).run(|v| *v).expect("a run");
    let minus = sub.provide_named("arg", -1).run(|v| *v).expect("a run");
    assert_eq!((plus, minus), (230, 228));
}

// ---- what a run owns and what it shares ----

/// A named `String` made for every run from the local `i32`, released after the run.
fn request(j: &Journal, name: &str, deps: &[&str]) -> drist::Bound<String> {
    let (j, name_owned) = (j.clone(), name.to_string());
    let mut bound = make::<String>().named(name).from(move |id: &i32| {
        j.write(format!("open {name_owned}#{id}"));
        let (j, made) = (j.clone(), format!("{name_owned}#{id}"));
        Lifecycle::new(made.clone(), move || j.write(format!("close {made}")))
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

#[test]
fn subcontext_runs_own_their_components() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        res(&j, "unused", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            request(&j, "handler", &["session"]),
        ])
        .extract_with(
            Functoid::of(|h: &String, pool: &String| format!("{h}@{pool}"))
                .annotate_arg(0, "handler")
                .annotate_arg(1, "pool")
        )
        .local::<i32>(),
    ];
    let locator = must_produce(
        &Injector::new(),
        &module,
        (),
        Roots::of::<Subcontext<String>>(),
    );
    // what the runs share is made once, with the locator; nothing of a run exists yet
    assert_eq!(j.take(), ["open pool"]);
    let sub = locator.get::<Subcontext<String>>().expect("the root");
    for id in 1..=2 {
        let got = sub
            .provide(id)
            .run(|v| {
                j.write("use");
                v.clone()
            })
            .expect("a run");
        assert_eq!(got, format!("handler#{id}@pool"));
        // constructed for the run and released after the function
        assert_eq!(
            j.take(),
            [
                format!("open session#{id}"),
                format!("open handler#{id}"),
                "use".to_string(),
                format!("close handler#{id}"),
                format!("close session#{id}"),
            ]
        );
    }
    // what the function returns comes back, an error too
    let returned = sub.provide(3).run(|_| Err::<(), Boom>(BOOM));
    assert!(matches!(returned, Ok(Err(BOOM))), "{returned:?}");
    assert!(
        j.take()
            .ends_with(&["close handler#3".to_string(), "close session#3".to_string()])
    );
    // a panic of the function passes through after the release
    let payload = catch_unwind(AssertUnwindSafe(|| {
        sub.provide(4).run(|_| -> () { panic!("stop") })
    }))
    .expect_err("the panic passes through");
    assert_eq!(payload_text(&*payload), "stop");
    let lines = j.take();
    assert!(
        lines.ends_with(&["close handler#4".to_string(), "close session#4".to_string()]),
        "{lines:?}"
    );
    // closing the locator ends the subcontext; what it shared is released then
    locator.close().expect("nothing fails");
    assert_eq!(j.take(), ["close pool"]);
    let refused = sub.provide(5).run(|_| ());
    assert!(
        matches!(
            refused,
            Err(Error::Subcontext(SubcontextError::Closed { .. }))
        ),
        "{refused:?}"
    );
}

#[test]
fn subcontext_run_failures() {
    let j = Journal::new();
    let module = module![
        make_subcontext::<i32>(module![
            res(&j, "a", &[]),
            make::<i32>()
                .from(|n: &i32, flag: &bool| -> Result<i32, Boom> {
                    if *flag { Err(BOOM) } else { Ok(n * 2) }
                })
                .annotate_arg(0, "n")
                .add_dependency_named::<String>("a"),
        ])
        .local_named::<i32>("n")
        .local::<bool>()
        .local::<f64>(),
        make_subcontext::<String>(module![res(&j, "b", &[])]).extract_with(
            Functoid::of(|_: &String| -> Result<String, Boom> { Err(BOOM) }).annotate_arg(0, "b")
        ),
    ];
    let locator = must_produce(
        &Injector::new(),
        &module,
        (),
        Roots::of::<Subcontext<i32>>().and::<Subcontext<String>>(),
    );
    let sub = locator.get::<Subcontext<i32>>().expect("a root");
    let key = DIKey::of::<Subcontext<i32>>();
    let got = sub
        .provide_named("n", 21)
        .provide(false)
        .run(|v| *v)
        .expect("a run");
    assert_eq!(got, 42);
    j.take();
    let never = |_: &i32| -> i32 { panic!("the function ran") };
    type Attempt = Box<dyn Fn(&Subcontext<i32>) -> Result<i32, Error>>;
    let cases: Vec<(&str, Attempt, SubcontextError)> = vec![
        (
            "bool is not given",
            Box::new(move |s| s.provide_named("n", 21).run(never)),
            SubcontextError::NotGiven {
                subcontext: key.clone(),
                key: DIKey::of::<bool>(),
            },
        ),
        (
            "i32@n is not given",
            Box::new(move |s| s.provide(false).run(never)),
            SubcontextError::NotGiven {
                subcontext: key.clone(),
                key: DIKey::named::<i32>("n"),
            },
        ),
        (
            "String is not declared",
            Box::new(move |s| {
                s.provide_named("n", 21)
                    .provide(false)
                    .provide("x".to_string())
                    .run(never)
            }),
            SubcontextError::NotLocal {
                subcontext: key.clone(),
                key: DIKey::of::<String>(),
            },
        ),
        (
            "i32 is not declared",
            Box::new(move |s| {
                s.provide_named("n", 21)
                    .provide(false)
                    .provide(1)
                    .run(never)
            }),
            SubcontextError::NotLocal {
                subcontext: key.clone(),
                key: DIKey::of::<i32>(),
            },
        ),
        (
            "bool is given twice",
            Box::new(move |s| {
                s.provide_named("n", 21)
                    .provide(false)
                    .provide(true)
                    .run(never)
            }),
            SubcontextError::GivenTwice {
                subcontext: key.clone(),
                key: DIKey::of::<bool>(),
            },
        ),
        (
            "nothing is given",
            Box::new(move |s| s.run(never)),
            SubcontextError::NotGiven {
                subcontext: key.clone(),
                key: DIKey::named::<i32>("n"),
            },
        ),
    ];
    for (what, attempt, expected) in cases {
        match attempt(&sub) {
            Err(Error::Subcontext(error)) => assert_eq!(error, expected, "{what}"),
            other => panic!("{what}: {other:?}"),
        }
        assert!(j.take().is_empty(), "{what}: something ran");
    }
    // a declared local dependency that nothing needs may be given or not
    let got = sub
        .provide_named("n", 21)
        .provide(false)
        .provide(1.5f64)
        .run(|v| *v)
        .expect("a run");
    assert_eq!(got, 42);
    j.take();
    // a constructor of the run fails: what the run acquired is released
    match sub.provide_named("n", 21).provide(true).run(never) {
        Err(Error::Provisioning(error)) => match &error.failure {
            ProvisioningFailure::Constructor { key, cause, .. } => {
                assert_eq!(key, &DIKey::of::<i32>());
                assert!(is_boom(cause, BOOM));
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    assert_eq!(j.take(), ["open a", "close a"]);
    // so it is when the extractor fails
    let extracting = locator.get::<Subcontext<String>>().expect("a root");
    match extracting.run(|_| -> () { panic!("ran") }) {
        Err(Error::Provisioning(error)) => match &error.failure {
            ProvisioningFailure::Constructor { key, cause, .. } => {
                assert_eq!(key, &DIKey::of::<String>());
                assert!(is_boom(cause, BOOM));
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    assert_eq!(j.take(), ["open b", "close b"]);
}

struct Tx {
    request: String,
    user: String,
    db: String,
}

#[test]
fn subcontexts_nest() {
    // request > transaction; the inner run sees the outer run's components and local
    // dependencies
    let inner = make_subcontext::<Tx>(module![
        make::<Tx>()
            .from(|request: &String, user: &String, db: &String| Tx {
                request: request.clone(),
                user: user.clone(),
                db: db.clone()
            })
            .annotate_arg(0, "request")
            .annotate_arg(1, "user")
            .annotate_arg(2, "db")
    ]);
    let outer = make_subcontext::<Vec<String>>(module![
        inner,
        make::<String>()
            .named("user")
            .from(|request: &String| format!("user-of-{request}"))
            .annotate_arg(0, "request"),
        make::<Vec<String>>().from(|tx: &Subcontext<Tx>| -> Result<Vec<String>, Error> {
            let mut out = Vec::new();
            for _ in 0..2 {
                out.push(tx.run(|t| format!("{}/{}/{}", t.request, t.user, t.db))?);
            }
            Ok(out)
        }),
    ])
    .local_named::<String>("request");
    let module = module![
        outer,
        make::<String>().named("db").from_value("db".to_string())
    ];
    let locator = must_produce(
        &Injector::new(),
        &module,
        (),
        Roots::of::<Subcontext<Vec<String>>>(),
    );
    let got = locator
        .get::<Subcontext<Vec<String>>>()
        .expect("the root")
        .provide_named("request", "r1".to_string())
        .run(|v| v.clone())
        .expect("a run");
    assert_eq!(got, ["r1/user-of-r1/db", "r1/user-of-r1/db"]);
    // the outer locator made what both levels share, and only that
    assert_eq!(
        locator.keys(),
        [s("db"), DIKey::of::<Subcontext<Vec<String>>>()]
    );
    verified(&module, Roots::of::<Subcontext<Vec<String>>>());
}

const THREADS: i32 = 16;
const RUNS: i32 = 100;

#[test]
fn subcontext_concurrent_runs() {
    let module = module![
        globals(),
        make_subcontext::<i32>(module![
            make::<dyn LocalService>().from(new_local_service_good)
        ])
        .extract_with(local_sum)
        .local::<Arg>(),
    ];
    let (sub, locator) = get_sub::<i32>(&module, (), None);
    std::thread::scope(|scope| {
        for g in 0..THREADS {
            let sub = &sub;
            scope.spawn(move || {
                for i in 0..RUNS {
                    let arg = g * RUNS + i;
                    let got = sub.provide(Arg(arg)).run(|v| *v).expect("a run");
                    assert_eq!(got, arg + 42 + 88 + 99, "run {arg}");
                }
            });
        }
    });
    locator.close().expect("nothing fails");
}

// ---- planning ----

fn kinds_and_keys(plan: &drist::Plan) -> Vec<(StepKind, DIKey)> {
    plan.steps()
        .iter()
        .map(|s| (s.kind(), s.key().clone()))
        .collect()
}

#[test]
fn subcontext_in_plans() {
    let subcontext = || {
        make_subcontext::<i32>(module![
            make::<dyn LocalService>().from(new_local_service_good)
        ])
        .extract_with(local_sum)
        .local::<Arg>()
    };
    let module = module![
        globals(),
        // shadowed inside the subcontext by a local dependency
        make::<Arg>().from_value(Arg(1)),
        subcontext().local::<bool>(),
        make::<String>().from(|_: &Subcontext<i32>| String::new()),
    ];
    let plan = Injector::new()
        .plan(&module, (), Roots::of::<String>())
        .expect("a plan");
    // what the runs take from the module is made before the subcontext; the Arg of the module
    // is not needed
    assert_eq!(
        kinds_and_keys(&plan),
        [
            (StepKind::Make, DIKey::of::<GlobalServiceDependency>()),
            (StepKind::Make, DIKey::of::<GlobalService>()),
            (StepKind::Make, DIKey::of::<Subcontext<i32>>()),
            (StepKind::Make, DIKey::of::<String>()),
        ]
    );
    let step = plan.step(&DIKey::of::<Subcontext<i32>>()).expect("a step");
    assert_eq!(step.dependencies(), [DIKey::of::<GlobalService>()]);
    let subplan = step.subplan().expect("the plan of a run");
    // also when the module defines the subcontext first
    let reordered = module![subcontext(), globals()];
    let steps = Injector::new()
        .plan(&reordered, (), Roots::of::<Subcontext<i32>>())
        .expect("a plan");
    assert_eq!(steps.steps().len(), 3);
    assert_eq!(steps.steps()[2].key(), &DIKey::of::<Subcontext<i32>>());
    let binding: &Binding = step.binding().expect("the binding of the subcontext");
    let (_, locals) = binding.subcontext().expect("a subcontext");
    assert_eq!(locals, [DIKey::of::<Arg>(), DIKey::of::<bool>()]);
    assert!(
        plan.steps()[0]
            .binding()
            .expect("a binding")
            .subcontext()
            .is_none(),
        "an ordinary binding claims a subcontext"
    );
    // the plan of a run: what comes from outside, the local dependency that is needed, what is
    // made
    assert_eq!(
        kinds_and_keys(subplan),
        [
            (StepKind::Import, DIKey::of::<GlobalService>()),
            (StepKind::Local, DIKey::of::<Arg>()),
            (StepKind::Make, DIKey::of::<dyn LocalService>()),
        ]
    );
    assert_eq!(subplan.roots(), [DIKey::of::<dyn LocalService>()]);
    let text = plan.to_string();
    for fragment in [
        "Subcontext<i32>",
        "GlobalService",
        "dyn LocalService",
        "Arg",
        "new_local_service_good",
    ] {
        assert!(
            text.contains(fragment),
            "the rendering lacks {fragment}:\n{text}"
        );
    }
}

#[test]
fn subcontext_planning_failures() {
    let at_needs = line!() + 1;
    let needs = make::<dyn LocalService>().from(new_local_service_good);
    let missing = module![
        make::<GlobalServiceDependency>().from_value(GlobalServiceDependency),
        make::<GlobalService>().from(new_global_service),
        make_subcontext::<i32>(module![needs]).extract_with(local_sum),
    ];
    // a key that neither the subcontext nor the module binds is missing when the module is
    // planned
    let issues = plan_issues(&missing, (), Roots::of::<Subcontext<i32>>());
    assert_eq!(issues.len(), 1, "{issues:?}");
    let issue = &issues[0];
    assert_eq!(issue.kind, IssueKind::MissingBinding);
    assert_eq!(issue.key, DIKey::of::<Arg>());
    assert_eq!(
        issue.path,
        [
            DIKey::of::<Subcontext<i32>>(),
            DIKey::of::<dyn LocalService>(),
            DIKey::of::<Arg>()
        ]
    );
    assert_eq!(issue.bindings.len(), 1);
    assert_eq!(issue.bindings[0].origin().line(), at_needs);
    // the verifier says the same, without an activation
    let report = Injector::new().verify(&missing, Roots::of::<Subcontext<i32>>());
    assert_eq!(report.failures.len(), 1, "{report}");
    assert_eq!(report.failures[0].issue.kind, IssueKind::MissingBinding);
    assert_eq!(report.failures[0].issue.key, DIKey::of::<Arg>());
    assert_eq!(report.failures[0].issue.path, issue.path);

    // a component of the module that the runs need cannot itself need the subcontext
    let cyclic = module![
        make_subcontext::<i32>(module![
            make::<dyn LocalService>().from(new_local_service_good)
        ])
        .extract_with(local_sum),
        make::<GlobalService>()
            .from(|_: &Subcontext<i32>| -> GlobalService { panic!("planning runs nothing") }),
        make::<Arg>().from_value(Arg(0)),
    ];
    let issues = plan_issues(&cyclic, (), Roots::of::<Subcontext<i32>>());
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::DependencyCycle);
    assert_eq!(
        issues[0].cycle,
        [
            DIKey::of::<Subcontext<i32>>(),
            DIKey::of::<dyn LocalService>(),
            DIKey::of::<GlobalService>()
        ]
    );

    // an unused binding inside a subcontext; a module shared by two subcontexts
    let shared = module![
        make::<String>()
            .tagged(Repo::Prod)
            .from_value("p".to_string()),
        make::<String>()
            .tagged(Repo::Dummy)
            .from_value("d".to_string()),
        make::<String>().from_value("default".to_string()),
    ];
    let two = module![
        make_subcontext::<String>(shared.clone())
            .named("a")
            .tagged(World::Real),
        make_subcontext::<String>(shared)
            .named("a")
            .tagged(World::Mock),
    ];
    let root = || Roots::named::<Subcontext<String>>("a");
    let report = Injector::new().verify(&two, root());
    assert!(!report.ok());
    assert!(report.failures.is_empty(), "{report}");
    assert_eq!(report.unused.len(), 1, "{report}");
    assert!(report.unused[0].tags().is_empty(), "{report}");

    // One module serves two subcontexts. Its default is selected in the first, under dummy,
    // and never in the second, which exists under prod only: selected somewhere is not unused.
    let fork = module![
        make::<String>()
            .tagged(Repo::Prod)
            .from_value("p".to_string()),
        make::<String>().from_value("default".to_string()),
    ];
    let uneven = module![
        make_subcontext::<String>(fork.clone())
            .named("a")
            .tagged(World::Real),
        make_subcontext::<String>(fork)
            .named("a")
            .tagged((World::Mock, Repo::Prod)),
    ];
    let options = Verify::new().exclude((World::Mock, Repo::Dummy));
    let report = Injector::new().verify_with(&uneven, root(), &options);
    assert!(report.ok(), "{report}");
    // without the first subcontext nothing selects the default
    let report = Injector::new().verify_with(&uneven, root(), &options.exclude(World::Real));
    assert!(!report.ok());
    assert_eq!(report.unused.len(), 1, "{report}");
    assert!(report.unused[0].tags().is_empty(), "{report}");
}

// ---- definitions ----

fn only(module: Module) -> Binding {
    assert_eq!(module.bindings().len(), 1, "{module}");
    module.bindings()[0].clone()
}

fn locals_of(binding: &Binding) -> Vec<DIKey> {
    binding.subcontext().expect("a subcontext").1.to_vec()
}

/// An axis named like `Repo` with other choices.
#[allow(dead_code)]
mod odd {
    axis_by_hand!(OddRepo, "repo", [Prod = "prod", Other = "other"]);
}

#[test]
fn subcontext_definitions() {
    let inner = module![make::<i32>().from_value(1)];
    let at = line!() + 1;
    let base = make_subcontext::<i32>(inner.clone());
    let b = only(module![base.clone()]);
    assert_eq!(b.key(), &DIKey::of::<Subcontext<i32>>());
    assert_eq!(b.kind(), drist::BindingKind::Make);
    assert!(b.defects().is_empty());
    assert_eq!(b.origin().line(), at);
    let (m, locals) = b.subcontext().expect("a subcontext");
    assert!(locals.is_empty());
    assert_eq!(m.bindings().len(), 1);
    // every step is a definition of its own and leaves the one it started from as it was
    let named = base.clone().named("n").tagged(Repo::Prod).local::<String>();
    let more = named.clone().local::<bool>();
    let other = named.clone().local::<f64>();
    assert_eq!(
        locals_of(&only(module![more.clone()])),
        [DIKey::of::<String>(), DIKey::of::<bool>()]
    );
    assert_eq!(
        locals_of(&only(module![other.clone()])),
        [DIKey::of::<String>(), DIKey::of::<f64>()]
    );
    let nb = only(module![named.clone()]);
    assert_eq!(nb.key(), &DIKey::named::<Subcontext<i32>>("n"));
    assert_eq!(nb.tags().len(), 1);
    assert_eq!(nb.tags()[0].to_string(), "repo:prod");
    assert_eq!(
        module![base.clone(), named, more.clone(), other, base.clone(), more]
            .bindings()
            .len(),
        4
    );
    assert_eq!(
        only(module![base.clone()]).key(),
        &DIKey::of::<Subcontext<i32>>()
    );
    // grown one key at a time, then two siblings: what is derived from the first later must
    // not see what the second was given
    let mut grown = base;
    for name in ["a", "b", "c"] {
        grown = grown.local_named::<String>(name);
    }
    let first = grown.clone().local_named::<String>("first");
    let _second = grown.local_named::<String>("second");
    assert_eq!(
        locals_of(&only(module![first.named("later")])),
        [s("a"), s("b"), s("c"), s("first")]
    );

    // a mistake in the module of a subcontext
    let faulty = module![make_subcontext::<i32>(module![
        make::<i32>().from(|_: &String| 1).annotate_arg(3, "x")
    ])];
    let errors = faulty
        .validate()
        .expect_err("the inner mistake is reported");
    assert_eq!(errors.0.len(), 1, "{errors}");
    assert_eq!(errors.0[0].key, Some(DIKey::of::<i32>()));

    // an axis that only the module of a subcontext uses is an axis of the whole
    let two_axes = module![
        make::<i32>().tagged(Repo::Prod).from_value(1),
        make_subcontext::<i32>(module![
            make::<i32>().tagged(odd::OddRepo::Other).from_value(2)
        ]),
    ];
    let errors = two_axes.validate().expect_err("two axes are named repo");
    assert_eq!(errors.0.len(), 1, "{errors}");
    assert_eq!(errors.0[0].key, None, "{errors}");
}

#[test]
fn a_later_extract_with_replaces_a_faulty_one() {
    let inner = module![make::<i32>().from_value(1)];
    let replaced = module![
        make_subcontext::<i32>(inner)
            .extract_with(Functoid::of(|i: &i32| *i).annotate_arg(5, "x"))
            .extract_with(|i: &i32| *i)
    ];
    assert_eq!(replaced.validate(), Ok(()));
}

#[test]
fn the_plan_of_a_run_produced_directly_is_refused_for_its_local_dependency() {
    let app = module![
        make_subcontext::<usize>(module![make::<usize>().from(|text: &String| text.len())])
            .local::<String>()
    ];
    let plan = Injector::new()
        .plan(&app, (), Roots::of::<Subcontext<usize>>())
        .expect("a plan");
    let run = plan.steps()[0].subplan().expect("the plan of a run");
    let parent = Injector::new()
        .produce(
            &Injector::new()
                .plan(
                    &module![make::<String>().from_value("parent".to_string())],
                    (),
                    Roots::of::<String>(),
                )
                .expect("a plan"),
        )
        .expect("a locator");
    // neither alone nor with a parent that has a component of the key
    for injector in [Injector::new(), Injector::inherit(&parent)] {
        let failure = injector.produce(run).map(|_| ()).map_err(|e| e.failure);
        assert!(
            matches!(&failure, Err(ProvisioningFailure::LocalNotGiven { key }) if *key == DIKey::of::<String>()),
            "{failure:?}"
        );
    }
}

#[test]
fn the_undetermined_bindings_of_a_run_are_undetermined_bindings_of_the_plan() {
    let inner = || make::<u32>().from(|| 1u32).tagged(Repo::Prod);
    let app = module![make_subcontext::<Subcontext<u32>>(module![
        make_subcontext::<u32>(module![inner()])
    ])];
    let roots = Roots::of::<Subcontext<Subcontext<u32>>>();
    let injector = Injector::new();
    let open = injector.plan(&app, (), &roots).expect("a plan");
    let expected: Binding = only(module![inner()]);
    assert_eq!(open.undetermined(), [expected]);
    // the completion that removes the binding fails, the one that keeps it is determined
    assert!(injector.plan(&app, Repo::Dummy, &roots).is_err());
    let decided = injector.plan(&app, Repo::Prod, &roots).expect("a plan");
    assert!(decided.undetermined().is_empty());
}
