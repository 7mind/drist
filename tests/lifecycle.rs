//! A `Lifecycle` owns its release until it becomes a component: dropped before that, it
//! releases; taken apart with `into_value`, it does not.

#[macro_use]
mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc;

use drist::{
    Fiber, Functoid, Injector, Lifecycle, Report, Roots, StopToken, Subcontext, Verify, fork, make,
    make_subcontext, module,
};
use support::*;

fn resource(journal: &Journal, name: &'static str) -> Lifecycle<&'static str> {
    journal.write(format!("open {name}"));
    let journal = journal.clone();
    Lifecycle::new(name, move || journal.write(format!("close {name}")))
}

#[test]
fn a_lifecycle_that_is_dropped_releases_and_one_that_is_taken_apart_does_not() {
    let journal = Journal::new();
    drop(resource(&journal, "a"));
    assert_eq!(journal.take(), ["open a", "close a"]);

    let value = resource(&journal, "b").into_value();
    assert_eq!((value, journal.take()), ("b", vec!["open b".to_string()]));

    // a release that panics while its lifecycle is dropped does not take the process down
    drop(Lifecycle::new((), || -> () { panic!("release") }));
}

#[test]
fn map_keeps_the_release_and_runs_it_when_the_function_panics() {
    let journal = Journal::new();
    let mapped = resource(&journal, "a").map(str::len);
    assert_eq!(journal.take(), ["open a"]);
    drop(mapped);
    assert_eq!(journal.take(), ["close a"]);

    let panicked = catch_unwind(AssertUnwindSafe(|| {
        resource(&journal, "b").map(|_| -> usize { panic!("mapping") })
    }));
    assert!(panicked.is_err());
    assert_eq!(journal.take(), ["open b", "close b"]);
}

#[test]
fn a_mapping_that_panics_over_a_release_that_panics_lets_the_first_panic_continue() {
    let panicked = catch_unwind(|| {
        Lifecycle::new(1u8, || -> () { panic!("release") }).map(|_| -> u8 { panic!("mapping") })
    });
    let Err(payload) = panicked else {
        panic!("the mapping panicked")
    };
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"mapping"));
}

struct Unconvertible;
struct Converted;

impl From<Unconvertible> for Arc<Converted> {
    fn from(_: Unconvertible) -> Arc<Converted> {
        panic!("conversion")
    }
}

#[test]
fn a_conversion_that_panics_after_a_resource_was_acquired_releases_it() {
    let journal = Journal::new();
    let written = journal.clone();
    let app = module![make::<Converted>().from(move || {
        let written = written.clone();
        Lifecycle::new(Unconvertible, move || written.write("released"))
    })];
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        Injector::new().run(&app, (), |_: &Converted| ())
    }));
    assert!(outcome.is_err());
    assert_eq!(journal.take(), ["released"]);
}

#[test]
fn a_composed_constructor_releases_its_first_part_when_its_second_fails() {
    let journal = Journal::new();
    let first = {
        let journal = journal.clone();
        Functoid::of(move || resource(&journal, "first"))
    };
    let failing = Functoid::of(|| Err::<usize, std::io::Error>(std::io::Error::other("second")));
    let panicking = Functoid::of(|| -> usize { panic!("second") });
    let combine = |first: Lifecycle<&'static str>, second: Result<usize, std::io::Error>| {
        second.map(|length| first.map(|name| format!("{name}:{length}")))
    };
    let injector = Injector::new();

    let fails = module![make::<String>().from(first.clone().map2(failing, combine))];
    assert!(injector.run(&fails, (), |_: &String| ()).is_err());
    assert_eq!(journal.take(), ["open first", "close first"]);

    let panics = module![
        make::<String>().from(first.map2(panicking, |first, length| {
            first.map(|name| format!("{name}:{length}"))
        }))
    ];
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        injector.run(&panics, (), |_: &String| ())
    }));
    assert!(outcome.is_err());
    assert_eq!(journal.take(), ["open first", "close first"]);
}

#[test]
fn a_constructor_that_fails_after_it_started_a_worker_stops_the_worker() {
    let (stopped, has_stopped) = mpsc::channel();
    let module =
        module![
            make::<Fiber>().from(move || -> Result<Lifecycle<Fiber>, std::io::Error> {
                let stopped = stopped.clone();
                let _worker = fork(move |stop: StopToken| {
                    stop.wait();
                    stopped.send(()).expect("the test waits for the worker");
                })?;
                Err(std::io::Error::other("after the worker started"))
            })
        ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<Fiber>())
        .expect("a plan");
    assert!(injector.produce(&plan).is_err());
    // the worker was asked to stop and joined when its lifecycle was dropped
    has_stopped
        .try_recv()
        .expect("the worker has stopped by the time produce returns");
}

#[test]
fn a_subcontext_says_whether_a_run_has_to_be_awaited() {
    let plain = module![make_subcontext::<usize>(module![
        make::<usize>().from_value(1usize)
    ])];
    let extracting = module![
        make::<String>().from_value("text".to_string()),
        make_subcontext::<usize>(module![])
            .extract_with(|text: Arc<String>| async move { text.len() }),
    ];
    let injector = Injector::new();
    for (module, awaited) in [(plain, false), (extracting, true)] {
        let plan = injector
            .plan(&module, (), Roots::of::<Subcontext<usize>>())
            .expect("a plan");
        let locator = injector
            .produce(&plan)
            .expect("the application itself is synchronous");
        let subcontext = locator.get::<Subcontext<usize>>().expect("the subcontext");
        assert_eq!(subcontext.is_async(), awaited);
        assert_eq!(subcontext.run(|n| *n).is_err(), awaited);
    }
}

/// The module of a subcontext, built anew by every call.
fn per_request() -> drist::Module {
    module![
        make::<String>()
            .tagged(Mode::Live)
            .from(|| "one".to_string()),
        make::<String>()
            .tagged(Mode::Test)
            .from(|| "two".to_string()),
    ]
}

fn unused(report: &Report) -> usize {
    report.unused.len()
}

#[test]
fn a_definition_that_one_of_several_subcontexts_selects_is_not_unused() {
    // two subcontexts over the same definitions; the second is bound only where the first
    // choice holds, so its copy of the other definition is never selected there
    let app = module![
        make_subcontext::<String>(per_request()).named("everywhere"),
        make_subcontext::<String>(per_request())
            .named("narrow")
            .tagged(Mode::Live),
        make_subcontext::<String>(module![make::<String>().from(|| "default".to_string())])
            .named("narrow")
            .tagged(Mode::Test),
    ];
    let roots =
        Roots::named::<Subcontext<String>>("everywhere").and_named::<Subcontext<String>>("narrow");
    let report = Injector::new().verify_with(&app, roots, &Verify::new());
    assert!(report.failures.is_empty(), "{report}");
    assert_eq!(unused(&report), 0, "{report}");
}

#[test]
fn a_definition_that_a_failure_names_in_one_subcontext_is_not_unused_in_another() {
    // the shared definition conflicts with another one in the first subcontext, and the second
    // subcontext selects it only where the other choice does not replace it
    let shared = module![make::<String>().from(|| "shared".to_string())];
    let app = module![
        make_subcontext::<String>(module![
            &shared,
            make::<String>().from(|| "other".to_string())
        ])
        .named("conflict"),
        make_subcontext::<String>(module![
            &shared,
            make::<String>()
                .tagged(Mode::Live)
                .from(|| "live".to_string())
        ])
        .named("narrow")
        .tagged(Mode::Live),
    ];
    let roots =
        Roots::named::<Subcontext<String>>("conflict").and_named::<Subcontext<String>>("narrow");
    let report = Injector::new().verify_with(
        &app,
        roots,
        &Verify::new().provided_named::<Subcontext<String>>("narrow"),
    );
    assert_eq!(report.failures.len(), 1, "{report}");
    assert_eq!(unused(&report), 0, "{report}");
}

/// An error whose destructor panics.
#[derive(Debug)]
struct ExplosiveError;

impl std::fmt::Display for ExplosiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an error whose destructor panics")
    }
}

impl std::error::Error for ExplosiveError {}

impl Drop for ExplosiveError {
    fn drop(&mut self) {
        panic!("the destructor of an error panics");
    }
}

#[test]
fn a_dropped_lifecycle_whose_release_returns_an_error_that_panics_when_dropped_lets_the_panic_continue()
 {
    // the lifecycle is dropped by a panic that is under way: a second panic would abort
    let outcome = catch_unwind(|| {
        let _owned = Lifecycle::new(1u8, || Err::<(), ExplosiveError>(ExplosiveError));
        panic!("the constructor panics");
    });
    let payload = outcome.expect_err("the panic of the constructor continues");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the constructor panics")
    );
}
