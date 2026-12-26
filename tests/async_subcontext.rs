//! The asynchronous twins of the subcontext tests: runs with asynchronous constructors,
//! releases and extractors, their refusal by the synchronous `run`, failures, cancellation,
//! panics and runs from several threads.

#[macro_use]
mod support;
#[path = "support/executor.rs"]
mod executor;
#[path = "support/gore_provisioning.rs"]
mod gore;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use drist::{
    AsyncLifecycle, Bound, DIKey, Error, Functoid, Injector, Lifecycle, Locator, Module,
    ProvisioningFailure, Roots, Subcontext, SubcontextError, make, make_subcontext, module,
};
use executor::{Gate, block_on, poll_once, yield_now};
use gore::*;
use support::Journal;

const BOOM: Boom = Boom("boom");

/// A named `String` of a run, made from the local `i32` after a suspension, with an
/// asynchronous release.
fn async_request(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (j, name_owned) = (j.clone(), name.to_string());
    let mut bound = make::<String>().named(name).from(move |id: Arc<i32>| {
        let (j, name) = (j.clone(), name_owned.clone());
        async move {
            yield_now().await;
            let made = format!("{name}#{id}");
            j.write(format!("open {made}"));
            let closing = made.clone();
            AsyncLifecycle::new(made, move || async move {
                yield_now().await;
                j.write(format!("close {closing}"));
            })
        }
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A named `String` of a run, made synchronously from the local `i32`, with a synchronous
/// release.
fn request(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (j, name_owned) = (j.clone(), name.to_string());
    let mut bound = make::<String>().named(name).from(move |id: &i32| {
        let made = format!("{name_owned}#{id}");
        j.write(format!("open {made}"));
        let (j, closing) = (j.clone(), made.clone());
        Lifecycle::new(made, move || j.write(format!("close {closing}")))
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

fn assert_send<T: Send>(_: &T) {}

/// The `String` a run produces: what the handler made, at the pool.
fn extract() -> Functoid<String> {
    Functoid::of(|h: &String, pool: &String| format!("{h}@{pool}"))
        .annotate_arg(0, "handler")
        .annotate_arg(1, "pool")
}

/// The subcontext of `String` of a module, with the locator that holds it.
fn subcontext_of(module: &Module) -> (Arc<Subcontext<String>>, Locator) {
    let locator = must_produce(
        &Injector::new(),
        module,
        (),
        Roots::of::<Subcontext<String>>(),
    );
    let sub = locator.get::<Subcontext<String>>().expect("the root");
    (sub, locator)
}

#[test]
fn run_async_awaits_the_constructors_the_function_and_the_releases() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            async_request(&j, "handler", &["session"]),
        ])
        .extract_with(extract())
        .local::<i32>(),
    ];
    let (sub, locator) = subcontext_of(&module);
    // the plan around the subcontext is synchronous: a run is asked for on its own
    assert!(!locator.plan().is_async());
    assert_eq!(j.take(), ["open pool"]);
    for id in 1..=2 {
        let jr = j.clone();
        let got = block_on(sub.provide(id).run_async(|v: Arc<String>| async move {
            jr.write("use");
            yield_now().await;
            jr.write("used");
            v.to_string()
        }))
        .expect("a run");
        assert_eq!(got, format!("handler#{id}@pool"));
        assert_eq!(
            j.take(),
            [
                format!("open session#{id}"),
                format!("open handler#{id}"),
                "use".to_string(),
                "used".to_string(),
                format!("close handler#{id}"),
                format!("close session#{id}"),
            ]
        );
    }
    locator.close().expect("nothing fails");
    assert_eq!(j.take(), ["close pool"]);
}

#[test]
fn an_asynchronous_extractor_is_awaited() {
    let module = module![
        make::<String>()
            .named("pool")
            .from_value("pool".to_string()),
        make::<String>()
            .named("handler")
            .from_value("handler".to_string()),
        make_subcontext::<String>(Module::new()).extract_with(
            Functoid::of(|h: Arc<String>, pool: Arc<String>| async move {
                yield_now().await;
                format!("{h}@{pool}")
            })
            .annotate_arg(0, "handler")
            .annotate_arg(1, "pool")
        ),
    ];
    let (sub, _locator) = subcontext_of(&module);
    let running = sub.run_async(|v: Arc<String>| async move { v.to_string() });
    assert_send(&running);
    assert_eq!(block_on(running).expect("a run"), "handler@pool");
}

#[test]
fn the_synchronous_run_refuses_a_run_that_is_asynchronous() {
    let j = Journal::new();
    // an asynchronous constructor, a synchronous constructor with an asynchronous release, and
    // an asynchronous extractor: each makes a run asynchronous
    let async_release = make::<String>()
        .named("handler")
        .from(|| AsyncLifecycle::new("handler".to_string(), || async {}));
    let cases: Vec<(Module, Vec<DIKey>)> = vec![
        (
            module![
                res(&j, "pool", &[]),
                make_subcontext::<String>(module![async_request(&j, "handler", &[])])
                    .extract_with(extract())
                    .local::<i32>(),
            ],
            vec![s("handler")],
        ),
        (
            module![
                res(&j, "pool", &[]),
                make_subcontext::<String>(module![async_release]).extract_with(extract()),
            ],
            vec![s("handler")],
        ),
        (
            module![
                make::<String>()
                    .named("handler")
                    .from_value("h".to_string()),
                make_subcontext::<String>(module![res(&j, "pool", &[])]).extract_with(
                    Functoid::of(|h: Arc<String>, pool: Arc<String>| async move {
                        format!("{h}@{pool}")
                    })
                    .annotate_arg(0, "handler")
                    .annotate_arg(1, "pool")
                ),
            ],
            vec![DIKey::of::<String>()],
        ),
    ];
    for (module, keys) in cases {
        let (sub, locator) = subcontext_of(&module);
        j.take();
        match sub.provide(1).run(|_| -> () { panic!("ran") }) {
            Err(Error::Subcontext(SubcontextError::Asynchronous {
                subcontext,
                keys: refused,
            })) => {
                assert_eq!(subcontext, DIKey::of::<Subcontext<String>>());
                assert_eq!(refused, keys);
            }
            other => panic!("{other:?}"),
        }
        assert!(j.take().is_empty(), "something ran");
        drop(sub);
        locator.close().expect("nothing fails");
    }
}

#[test]
fn the_plan_of_a_subcontext_says_on_its_own_whether_a_run_is_awaited() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![async_request(&j, "handler", &[])])
            .extract_with(extract())
            .local::<i32>(),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<Subcontext<String>>())
        .expect("a plan");
    // the application is produced synchronously; a run of its subcontext has to be awaited
    assert!(!plan.is_async());
    let locator = injector.produce(&plan).expect("a locator");
    let sub = locator.get::<Subcontext<String>>().expect("the subcontext");
    assert!(sub.plan().is_async());
    drop(sub);
    locator.close().expect("nothing fails");
}

#[test]
fn a_failure_in_the_middle_of_an_asynchronous_run_releases_everything_in_reverse() {
    let j = Journal::new();
    let jf = j.clone();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            async_request(&j, "handler", &["session"]),
            make::<String>()
                .named("fail")
                .from(move || {
                    let j = jf.clone();
                    async move {
                        yield_now().await;
                        j.write("try");
                        Err::<String, Boom>(BOOM)
                    }
                })
                .add_dependency_named::<String>("handler"),
        ])
        .extract_with(
            Functoid::of(|_: &String| -> String { panic!("the extractor ran") })
                .annotate_arg(0, "fail")
        )
        .local::<i32>(),
    ];
    let (sub, _locator) = subcontext_of(&module);
    j.take();
    let result = block_on(
        sub.provide(1)
            .run_async(|_: Arc<String>| async { panic!("the function ran") }),
    );
    match result {
        Err(Error::Provisioning(error)) => {
            match &error.failure {
                ProvisioningFailure::Constructor { key, cause, .. } => {
                    assert_eq!(key, &s("fail"));
                    assert!(is_boom(cause, BOOM));
                }
                other => panic!("{other:?}"),
            }
            assert!(error.cleanup.is_empty(), "{error}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        j.take(),
        [
            "open session#1",
            "open handler#1",
            "try",
            "close handler#1",
            "close session#1"
        ]
    );
}

#[test]
fn dropping_the_future_of_a_run_runs_its_synchronous_releases() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            async_request(&j, "handler", &["session"]),
        ])
        .extract_with(extract())
        .local::<i32>(),
    ];
    let (sub, locator) = subcontext_of(&module);
    j.take();
    let gate = Gate::new();
    let waiting = gate.clone();
    let mut future = Box::pin(
        sub.provide(1)
            .run_async(move |_: Arc<String>| waiting.wait()),
    );
    const POLLS: usize = 100;
    for _ in 0..POLLS {
        if gate.arrived() == 1 {
            break;
        }
        assert!(poll_once(future.as_mut()).is_pending());
    }
    assert_eq!(gate.arrived(), 1, "the run did not reach the function");
    assert_eq!(j.take(), ["open session#1", "open handler#1"]);
    drop(future);
    // as by dropping a locator: the asynchronous release of the handler does not run
    assert_eq!(j.take(), ["close session#1"]);
    // the subcontext and what the runs share are untouched
    let got = block_on(
        sub.provide(2)
            .run_async(|v: Arc<String>| async move { v.to_string() }),
    );
    assert_eq!(got.expect("a run"), "handler#2@pool");
    j.take();
    drop(sub);
    locator.close().expect("nothing fails");
    assert_eq!(j.take(), ["close pool"]);
}

#[test]
fn a_panic_of_the_function_of_run_async_passes_through_after_the_synchronous_releases() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            request(&j, "handler", &["session"]),
        ])
        .extract_with(extract())
        .local::<i32>(),
    ];
    let (sub, _locator) = subcontext_of(&module);
    j.take();
    let payload = catch_unwind(AssertUnwindSafe(|| {
        block_on(sub.provide(1).run_async(|_: Arc<String>| async {
            yield_now().await;
            if true {
                panic!("stop");
            }
        }))
    }))
    .expect_err("the panic passes through");
    assert_eq!(payload_text(&*payload), "stop");
    assert_eq!(
        j.take(),
        [
            "open session#1",
            "open handler#1",
            "close handler#1",
            "close session#1"
        ]
    );
}

#[test]
fn what_a_run_produced_outlives_the_run() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            async_request(&j, "handler", &["session"]),
        ])
        .extract_with(extract())
        .local::<i32>(),
    ];
    let (sub, _locator) = subcontext_of(&module);
    let kept =
        block_on(sub.provide(7).run_async(|v: Arc<String>| async move { v })).expect("a run");
    assert!(
        j.lines()
            .ends_with(&["close handler#7".to_string(), "close session#7".to_string()])
    );
    assert_eq!(kept.as_str(), "handler#7@pool");
}

const THREADS: i32 = 8;
const RUNS: i32 = 50;

#[test]
fn one_subcontext_runs_asynchronously_on_several_threads_at_once() {
    let j = Journal::new();
    let module = module![
        res(&j, "pool", &[]),
        make_subcontext::<String>(module![
            request(&j, "session", &["pool"]),
            async_request(&j, "handler", &["session"]),
        ])
        .extract_with(extract())
        .local::<i32>(),
    ];
    let (sub, locator) = subcontext_of(&module);
    std::thread::scope(|scope| {
        for g in 0..THREADS {
            let sub = &sub;
            scope.spawn(move || {
                for i in 0..RUNS {
                    let id = g * RUNS + i;
                    let got = block_on(sub.provide(id).run_async(|v: Arc<String>| async move {
                        yield_now().await;
                        v.to_string()
                    }))
                    .expect("a run");
                    assert_eq!(got, format!("handler#{id}@pool"));
                }
            });
        }
    });
    drop(sub);
    locator.close().expect("nothing fails");
    let lines = j.take();
    let opened = lines.iter().filter(|l| l.starts_with("open ")).count();
    let closed = lines.iter().filter(|l| l.starts_with("close ")).count();
    let runs = usize::try_from(THREADS * RUNS).expect("positive");
    assert_eq!(opened, 2 * runs + 1);
    assert_eq!(opened, closed);
}

/// Writes to the journal when it is dropped.
struct Noted(Journal);

impl Drop for Noted {
    fn drop(&mut self) {
        self.0.write("dropped");
    }
}

#[test]
fn what_a_run_extracted_is_released_before_it_is_let_go_of() {
    let journal = Journal::new();
    let written = journal.clone();
    let module = module![make_subcontext::<Noted>(module![]).extract_with(move || {
        let released = written.clone();
        Lifecycle::new(Noted(written.clone()), move || released.write("released"))
    })];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<Subcontext<Noted>>())
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    let subcontext = locator.get::<Subcontext<Noted>>().expect("the subcontext");
    subcontext.run(|_| ()).expect("a run");
    assert_eq!(journal.take(), ["released", "dropped"]);
    block_on(subcontext.run_async(|_| async {})).expect("a run");
    assert_eq!(journal.take(), ["released", "dropped"]);
}
