//! The asynchronous twins of the provisioning tests, and what Rust adds to them: panics of
//! constructors and releases, components that outlive their locator, and locators shared by
//! threads.

#[macro_use]
mod support;
#[path = "support/executor.rs"]
mod executor;
#[path = "support/gore_provisioning.rs"]
mod gore;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use drist::{
    AsyncLifecycle, Bound, DIKey, Error, Functoid, Injector, Lifecycle, Locator, Module, Plan,
    ProvisioningFailure, ReleaseFailure, Roots, make, module,
};
use executor::{Gate, block_on, poll_once, yield_now};
use gore::*;
use support::Journal;

const BOOM: Boom = Boom("boom");

/// A named `String` whose constructor is synchronous and whose release is asynchronous: it
/// suspends before it writes to the journal.
fn async_release(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (j, name_owned) = (j.clone(), name.to_string());
    let mut bound = make::<String>().named(name).from(move || {
        j.write(format!("open {name_owned}"));
        let (j, name) = (j.clone(), name_owned.clone());
        AsyncLifecycle::new(name_owned.clone(), move || async move {
            yield_now().await;
            j.write(format!("close {name}"));
        })
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A named `String` whose constructor suspends before it acquires, with a synchronous release.
fn async_open(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (j, name_owned) = (j.clone(), name.to_string());
    let mut bound = make::<String>().named(name).from(move || {
        let (j, name) = (j.clone(), name_owned.clone());
        async move {
            yield_now().await;
            j.write(format!("open {name}"));
            let closing = j.clone();
            let value = name.clone();
            Lifecycle::new(value, move || closing.write(format!("close {name}")))
        }
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A named `String` that is a resource with an asynchronous acquisition and an asynchronous
/// release.
fn async_resource(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (opened, closed) = (j.clone(), j.clone());
    let name_owned = name.to_string();
    let mut bound = make::<String>().named(name).from_resource(
        move || {
            let (j, name) = (opened.clone(), name_owned.clone());
            async move {
                yield_now().await;
                j.write(format!("open {name}"));
                name
            }
        },
        move |value: Arc<String>| {
            let j = closed.clone();
            async move {
                yield_now().await;
                j.write(format!("close {value}"));
            }
        },
    );
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A named `String` whose constructor suspends and then fails.
fn async_failure(j: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let j = j.clone();
    let mut bound = make::<String>().named(name).from(move || {
        let j = j.clone();
        async move {
            yield_now().await;
            j.write("try");
            Err::<String, Boom>(BOOM)
        }
    });
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

fn plan_of(module: &Module, root: &str) -> Plan {
    Injector::new()
        .plan(module, (), Roots::named::<String>(root))
        .expect("a plan")
}

fn assert_send<T: Send>(_: &T) {}
fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn the_library_types_and_futures_cross_threads() {
    assert_send_sync::<Injector>();
    assert_send_sync::<Locator>();
    assert_send_sync::<Plan>();
    assert_send_sync::<Module>();
    let injector = Injector::new();
    let plan = plan_of(&module![make::<String>().named("x").from(String::new)], "x");
    let producing = injector.produce_async(&plan);
    assert_send(&producing);
    let locator = block_on(producing).expect("a locator");
    let closing = locator.close_async();
    assert_send(&closing);
    block_on(closing).expect("nothing to release");
    let empty = Module::new();
    let running = injector.run_async(&empty, (), || async {});
    assert_send(&running);
    block_on(running).expect("nothing to run");
}

#[test]
fn asynchronous_constructors_and_releases_are_awaited_in_order() {
    let j = Journal::new();
    let module = module![
        res(&j, "a", &[]),
        async_release(&j, "b", &["a"]),
        async_open(&j, "c", &["b"]),
        async_resource(&j, "d", &["c"]),
    ];
    let plan = plan_of(&module, "d");
    assert!(plan.is_async());
    let injector = Injector::new();
    let locator = block_on(injector.produce_async(&plan)).expect("a locator");
    assert_eq!(j.take(), ["open a", "open b", "open c", "open d"]);
    assert_eq!(
        locator.get_named::<String>("d").expect("the root").as_str(),
        "d"
    );
    block_on(locator.close_async()).expect("the releases succeed");
    assert_eq!(j.take(), ["close d", "close c", "close b", "close a"]);
}

#[test]
fn run_async_awaits_the_function_before_the_release() {
    let j = Journal::new();
    let module = module![res(&j, "a", &[]), async_release(&j, "b", &["a"])];
    let jr = j.clone();
    let function = Functoid::of(move |b: Arc<String>| {
        let j = jr.clone();
        async move {
            j.write(format!("run {b}"));
            yield_now().await;
            j.write("run done");
            b.len()
        }
    })
    .annotate_arg(0, "b");
    let length = block_on(Injector::new().run_async(&module, (), function)).expect("a run");
    assert_eq!(length, 1);
    assert_eq!(
        j.take(),
        [
            "open a", "open b", "run b", "run done", "close b", "close a"
        ]
    );
}

#[test]
fn a_failure_in_the_middle_of_an_asynchronous_plan_releases_everything_in_reverse() {
    let j = Journal::new();
    let module = module![
        res(&j, "a", &[]),
        async_release(&j, "b", &["a"]),
        async_resource(&j, "c", &["b"]),
        async_failure(&j, "fail", &["c"]),
        res(&j, "after", &["fail"]),
    ];
    let plan = plan_of(&module, "after");
    let error = block_on(Injector::new().produce_async(&plan)).expect_err("a constructor fails");
    match &error.failure {
        ProvisioningFailure::Constructor { key, cause, .. } => {
            assert_eq!(key, &s("fail"));
            assert!(is_boom(cause, BOOM));
        }
        other => panic!("{other:?}"),
    }
    assert!(error.cleanup.is_empty(), "{error}");
    assert_eq!(
        j.take(),
        [
            "open a", "open b", "open c", "try", "close c", "close b", "close a"
        ]
    );

    // an asynchronous release that fails during the cleanup is reported next to the failure
    let leaky = make::<String>().named("leaky").from(|| {
        AsyncLifecycle::new("leaky".to_string(), || async {
            yield_now().await;
            Err::<(), Boom>(Boom("leak"))
        })
    });
    let module = module![
        res(&j, "a", &[]),
        leaky.add_dependency_named::<String>("a"),
        async_failure(&j, "fail", &["leaky"]),
    ];
    let error = block_on(Injector::new().produce_async(&plan_of(&module, "fail")))
        .expect_err("a constructor fails");
    assert_eq!(error.cleanup.len(), 1, "{error}");
    assert!(release_failed_with(
        &error.cleanup[0],
        &s("leaky"),
        Boom("leak")
    ));
    assert_eq!(j.take(), ["open a", "try", "close a"]);
}

/// Polls a future until the gate counts `arrivals`, and returns it unfinished.
fn drive_to<F: std::future::Future>(
    mut future: std::pin::Pin<Box<F>>,
    gate: &Gate,
    arrivals: usize,
) -> std::pin::Pin<Box<F>> {
    const POLLS: usize = 100;
    for _ in 0..POLLS {
        if gate.arrived() == arrivals {
            return future;
        }
        assert!(
            poll_once(future.as_mut()).is_pending(),
            "the future finished before it reached the gate"
        );
    }
    panic!("the future did not reach the gate in {POLLS} polls");
}

#[test]
fn dropping_the_future_of_produce_async_runs_the_synchronous_releases() {
    let j = Journal::new();
    let gate = Gate::new();
    let waiting = gate.clone();
    let module = module![
        res(&j, "a", &[]),
        async_release(&j, "b", &["a"]),
        make::<String>()
            .named("c")
            .from(move || {
                let wait = waiting.wait();
                async move {
                    wait.await;
                    "c".to_string()
                }
            })
            .add_dependency_named::<String>("b"),
    ];
    let plan = plan_of(&module, "c");
    let injector = Injector::new();
    let future = drive_to(Box::pin(injector.produce_async(&plan)), &gate, 1);
    assert_eq!(j.take(), ["open a", "open b"]);
    drop(future);
    // what was acquired is released as by dropping a locator: asynchronous releases do not run
    assert_eq!(j.take(), ["close a"]);
}

#[test]
fn dropping_the_future_of_produce_async_during_a_cleanup_runs_the_synchronous_releases() {
    let j = Journal::new();
    let gate = Gate::new();
    let waiting = gate.clone();
    let module = module![
        res(&j, "a", &[]),
        make::<String>()
            .named("b")
            .from(move || {
                let wait = waiting.wait();
                AsyncLifecycle::new("b".to_string(), move || wait)
            })
            .add_dependency_named::<String>("a"),
        async_failure(&j, "fail", &["b"]),
    ];
    let plan = plan_of(&module, "fail");
    let injector = Injector::new();
    // the failure starts the cleanup, which waits in the asynchronous release of b
    let future = drive_to(Box::pin(injector.produce_async(&plan)), &gate, 1);
    assert_eq!(j.take(), ["open a", "try"]);
    drop(future);
    assert_eq!(j.take(), ["close a"]);
}

#[test]
fn dropping_the_future_of_close_async_runs_the_synchronous_releases() {
    let j = Journal::new();
    let gate = Gate::new();
    let waiting = gate.clone();
    let module = module![
        res(&j, "a", &[]),
        make::<String>()
            .named("b")
            .from(move || {
                let wait = waiting.wait();
                AsyncLifecycle::new("b".to_string(), move || wait)
            })
            .add_dependency_named::<String>("a"),
    ];
    let locator = block_on(Injector::new().produce_async(&plan_of(&module, "b"))).expect("made");
    assert_eq!(j.take(), ["open a"]);
    let future = drive_to(Box::pin(locator.close_async()), &gate, 1);
    drop(future);
    // the future owned the locator, and dropping a locator releases what it acquired
    assert_eq!(j.take(), ["close a"]);
}

#[test]
fn dropping_the_future_of_run_async_runs_the_synchronous_releases() {
    let j = Journal::new();
    let gate = Gate::new();
    let module = module![res(&j, "a", &[]), async_release(&j, "b", &["a"])];
    let waiting = gate.clone();
    let function = Functoid::of(move |_: Arc<String>| waiting.wait()).annotate_arg(0, "b");
    let injector = Injector::new();
    let future = drive_to(
        Box::pin(injector.run_async(&module, (), function)),
        &gate,
        1,
    );
    assert_eq!(j.take(), ["open a", "open b"]);
    drop(future);
    assert_eq!(j.take(), ["close a"]);
}

// ---- the refusals ----

#[test]
fn the_synchronous_calls_refuse_what_is_asynchronous() {
    let j = Journal::new();
    // an asynchronous release alone makes a plan asynchronous
    let module = module![res(&j, "a", &[]), async_release(&j, "b", &["a"])];
    let plan = plan_of(&module, "b");
    assert!(plan.is_async());
    let injector = Injector::new();
    match injector.produce(&plan) {
        Err(error) => assert!(
            matches!(&error.failure, ProvisioningFailure::Asynchronous { keys } if *keys == [s("b")]),
            "{error}"
        ),
        Ok(_) => panic!("an asynchronous plan was produced synchronously"),
    }
    let refused = injector.run(
        &module,
        (),
        Functoid::of(|_: &String| panic!("ran")).annotate_arg(0, "b"),
    );
    assert!(
        matches!(&refused, Err(Error::Provisioning(e)) if matches!(e.failure, ProvisioningFailure::Asynchronous { .. })),
        "{refused:?}"
    );
    assert!(j.take().is_empty(), "something ran");

    // close of a locator with an asynchronous release reports it and runs the others
    let locator = block_on(injector.produce_async(&plan)).expect("a locator");
    j.take();
    let errors = locator.close().expect_err("the release did not run");
    assert_eq!(errors.0.len(), 1, "{errors}");
    assert_eq!(errors.0[0].key, s("b"));
    assert!(matches!(errors.0[0].failure, ReleaseFailure::NeedsAsync));
    assert_eq!(j.take(), ["close a"]);
}

// ---- what Rust adds ----

#[test]
fn a_constructor_that_panics_releases_what_was_acquired_before_the_panic_continues() {
    let j = Journal::new();
    let module = module![
        res(&j, "a", &[]),
        res(&j, "b", &["a"]),
        make::<String>()
            .named("c")
            .from(|| -> String { panic!("bad") })
            .add_dependency_named::<String>("b"),
    ];
    let plan = plan_of(&module, "c");
    let payload = catch_unwind(AssertUnwindSafe(|| Injector::new().produce(&plan)))
        .expect_err("the panic continues");
    assert_eq!(payload_text(&*payload), "bad");
    assert_eq!(j.take(), ["open a", "open b", "close b", "close a"]);
}

fn panicking_after_an_asynchronous_release(j: &Journal) -> Module {
    let module = module![
        res(j, "a", &[]),
        async_release(j, "b", &["a"]),
        make::<String>()
            .named("c")
            .from(|| async {
                yield_now().await;
                if true {
                    panic!("bad");
                }
                String::new()
            })
            .add_dependency_named::<String>("b"),
    ];
    module
}

#[test]
fn an_asynchronous_constructor_that_panics_runs_the_synchronous_releases() {
    let j = Journal::new();
    let plan = plan_of(&panicking_after_an_asynchronous_release(&j), "c");
    let injector = Injector::new();
    let payload = catch_unwind(AssertUnwindSafe(|| block_on(injector.produce_async(&plan))))
        .expect_err("the panic continues");
    assert_eq!(payload_text(&*payload), "bad");
    let lines = j.take();
    assert!(lines.contains(&"close a".to_string()), "{lines:?}");
}

#[test]
fn an_asynchronous_constructor_that_panics_awaits_the_asynchronous_releases() {
    let j = Journal::new();
    let plan = plan_of(&panicking_after_an_asynchronous_release(&j), "c");
    let injector = Injector::new();
    let payload = catch_unwind(AssertUnwindSafe(|| block_on(injector.produce_async(&plan))))
        .expect_err("the panic continues");
    assert_eq!(payload_text(&*payload), "bad");
    assert_eq!(j.take(), ["open a", "open b", "close b", "close a"]);
}

fn panic_before_the_future() -> std::future::Ready<()> {
    panic!("before the future")
}

#[test]
fn a_release_that_panics_is_reported_and_the_others_still_run() {
    let j = Journal::new();
    let module = module![
        res(&j, "first", &[]),
        make::<String>()
            .named("sync")
            .from(|| Lifecycle::new("sync".to_string(), || -> () { panic!("sync bang") }))
            .add_dependency_named::<String>("first"),
        make::<String>()
            .named("future")
            .from(|| {
                AsyncLifecycle::new("future".to_string(), || async {
                    yield_now().await;
                    if true {
                        panic!("future bang");
                    }
                })
            })
            .add_dependency_named::<String>("sync"),
        make::<String>()
            .named("function")
            .from(|| AsyncLifecycle::new("function".to_string(), panic_before_the_future))
            .add_dependency_named::<String>("future"),
        res(&j, "last", &["function"]),
    ];
    let plan = plan_of(&module, "last");
    let locator = block_on(Injector::new().produce_async(&plan)).expect("a locator");
    j.take();
    let errors = block_on(locator.close_async()).expect_err("three releases panic");
    assert_eq!(j.take(), ["close last", "close first"]);
    let reported: Vec<(DIKey, Option<String>)> = errors
        .0
        .iter()
        .map(|e| (e.key.clone(), panic_message(&e.failure)))
        .collect();
    assert_eq!(
        reported,
        [
            (s("function"), Some("before the future".to_string())),
            (s("future"), Some("future bang".to_string())),
            (s("sync"), Some("sync bang".to_string())),
        ]
    );
}

#[test]
fn a_component_held_elsewhere_outlives_its_locator_and_is_released_all_the_same() {
    let released = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&released);
    let module = module![make::<Logger>().from_resource(
        || Logger {
            prefix: "kept".to_string()
        },
        move |_: &Logger| flag.store(true, Ordering::SeqCst)
    )];
    let injector = Injector::new();
    let locator = injector
        .produce(
            &injector
                .plan(&module, (), Roots::of::<Logger>())
                .expect("a plan"),
        )
        .expect("a locator");
    let held = locator.get::<Logger>().expect("the root");
    locator.close().expect("the release succeeds");
    assert!(released.load(Ordering::SeqCst));
    assert_eq!(held.prefix, "kept");
}

const READERS: usize = 8;
const READS: usize = 200;

#[test]
fn one_asynchronous_locator_is_read_from_several_threads_at_once() {
    let j = Journal::new();
    let module = module![res(&j, "a", &[]), async_resource(&j, "b", &["a"])];
    let locator =
        block_on(Injector::new().produce_async(&plan_of(&module, "b"))).expect("a locator");
    let first = locator.get_named::<String>("b").expect("the root");
    std::thread::scope(|scope| {
        for _ in 0..READERS {
            scope.spawn(|| {
                for _ in 0..READS {
                    let b = locator.get_named::<String>("b").expect("the root");
                    assert!(Arc::ptr_eq(&b, &first));
                    locator.get_named::<String>("a").expect("made");
                }
            });
        }
    });
    j.take();
    block_on(locator.close_async()).expect("the releases succeed");
    assert_eq!(j.take(), ["close b", "close a"]);
}

#[test]
fn produce_async_runs_on_another_thread() {
    let j = Journal::new();
    let module = module![res(&j, "a", &[]), async_resource(&j, "b", &["a"])];
    let plan = plan_of(&module, "b");
    let locator = std::thread::spawn(move || block_on(Injector::new().produce_async(&plan)))
        .join()
        .expect("no panic")
        .expect("a locator");
    std::thread::spawn(move || block_on(locator.close_async()))
        .join()
        .expect("no panic")
        .expect("the releases succeed");
    assert_eq!(j.take(), ["open a", "open b", "close b", "close a"]);
}

/// A panic payload, or a captured value, whose destructor panics.
struct PanicsWhenDropped;

impl Drop for PanicsWhenDropped {
    fn drop(&mut self) {
        panic!("dropped");
    }
}

#[test]
fn a_release_whose_panic_carries_a_value_that_panics_when_dropped_is_one_that_failed() {
    let journal = Journal::new();
    let written = journal.clone();
    let module = module![
        make::<String>().from(move || {
            let written = written.clone();
            Lifecycle::new("first".to_string(), move || written.write("first released"))
        }),
        make::<u8>().from(|_: &String| {
            Lifecycle::new(1u8, || -> () { std::panic::panic_any(PanicsWhenDropped) })
        }),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<u8>())
        .expect("a plan");
    let errors = injector
        .produce(&plan)
        .expect("a locator")
        .close()
        .expect_err("the release panicked");
    assert_eq!(errors.0.len(), 1);
    assert_eq!(errors.0[0].key, DIKey::of::<u8>());
    assert!(matches!(
        &errors.0[0].failure,
        ReleaseFailure::Failed(cause) if cause.is::<drist::PanicError>()
    ));
    assert_eq!(journal.take(), ["first released"]);
}

#[test]
fn a_dropped_locator_runs_the_releases_before_a_skipped_one_whose_capture_panics_when_dropped() {
    let journal = Journal::new();
    let written = journal.clone();
    let module = module![
        make::<String>().from(move || {
            let written = written.clone();
            Lifecycle::new("first".to_string(), move || written.write("first released"))
        }),
        make::<u8>().from(|_: &String| {
            let captured = PanicsWhenDropped;
            AsyncLifecycle::new(1u8, move || async move { drop(captured) })
        }),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<u8>())
        .expect("a plan");
    let locator = block_on(injector.produce_async(&plan)).expect("a locator");
    drop(locator);
    assert_eq!(journal.take(), ["first released"]);
}

#[test]
fn a_run_reports_the_mistakes_of_the_module_and_of_its_function_together() {
    let module = module![make::<u8>().from(|| 1u8).annotate_arg(10, "x")];
    let injector = Injector::new();
    let function = || Functoid::of(|| ()).annotate_arg(11, "y");
    let asynchronous = || Functoid::of(|| async {}).annotate_arg(11, "y");
    let outcomes = [
        injector.run(&module, (), function()),
        block_on(injector.run_async(&module, (), asynchronous())),
    ];
    for outcome in outcomes {
        let Err(Error::Definition(errors)) = outcome else {
            panic!("definition errors")
        };
        assert_eq!(errors.0.len(), 2, "{errors}");
        assert_eq!(errors.0[0].key, Some(DIKey::of::<u8>()));
        assert_eq!(errors.0[1].key, None);
    }
}
