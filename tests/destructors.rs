//! Destructors of the application that panic while a locator cleans up: the panic stays with the
//! locator, and every release still runs.

#[macro_use]
mod support;
#[path = "support/executor.rs"]
mod executor;

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use drist::{
    AsyncLifecycle, DIKey, Error, Injector, Lifecycle, ReleaseFailure, Roots, Subcontext, make,
    make_subcontext, module,
};
use executor::block_on;
use support::Journal;

/// A value whose destructor panics.
struct Explosive;

impl Drop for Explosive {
    fn drop(&mut self) {
        panic!("a destructor panics");
    }
}

fn resource(journal: &Journal, name: &'static str) -> Lifecycle<&'static str> {
    let journal = journal.clone();
    Lifecycle::new(name, move || journal.write(format!("close {name}")))
}

#[test]
fn a_value_given_to_a_run_whose_destructor_panics_is_a_release_that_failed() {
    let journal = Journal::new();
    let j = journal.clone();
    let per_run =
        module![make::<&'static str>().from(move |_: &Explosive| resource(&j, "session"))];
    let app = module![make_subcontext::<&'static str>(per_run).local::<Explosive>()];
    let injector = Injector::new();
    let plan = injector
        .plan(&app, (), Roots::of::<Subcontext<&'static str>>())
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    let runs = locator
        .get::<Subcontext<&'static str>>()
        .expect("the subcontext");

    let outcome = runs.provide(Explosive).run(|session| *session);
    // the release of the run ran, and the destructor of the given value is reported for its key
    assert_eq!(journal.take(), ["close session"]);
    let Err(Error::Release(errors)) = outcome else {
        panic!("the run reported nothing")
    };
    assert_eq!(errors.0.len(), 1);
    assert_eq!(errors.0[0].key, DIKey::of::<Explosive>());
    assert!(matches!(errors.0[0].failure, ReleaseFailure::Failed(_)));
    drop(runs);
    locator
        .close()
        .expect("the application itself releases well");
}

/// A future that is ready at once and whose destructor panics.
struct ExplosiveFuture;

impl Future for ExplosiveFuture {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        Poll::Ready(())
    }
}

impl Drop for ExplosiveFuture {
    fn drop(&mut self) {
        panic!("the destructor of a future panics");
    }
}

#[test]
fn a_future_of_a_release_whose_destructor_panics_is_a_release_that_failed() {
    let journal = Journal::new();
    let j = journal.clone();
    let app = module![
        make::<&'static str>().from(move || resource(&j, "first")),
        make::<u8>().from(|_: &&'static str| AsyncLifecycle::new(1u8, || ExplosiveFuture)),
    ];
    let injector = Injector::new();
    block_on(async {
        let plan = injector.plan(&app, (), Roots::of::<u8>()).expect("a plan");
        let locator = injector.produce_async(&plan).await.expect("a locator");
        // the destructor runs where the release is awaited: it is the failure of that release
        let errors = locator
            .close_async()
            .await
            .expect_err("the release of the second panicked");
        assert_eq!(errors.0.len(), 1);
        assert_eq!(errors.0[0].key, DIKey::of::<u8>());
        assert!(matches!(errors.0[0].failure, ReleaseFailure::Failed(_)));
    });
    assert_eq!(journal.take(), ["close first"]);
}

fn requests<T: Send + Sync + 'static>(
    app: drist::Module,
) -> (drist::Locator, std::sync::Arc<Subcontext<T>>) {
    let injector = Injector::new();
    let plan = injector
        .plan(&app, (), Roots::of::<Subcontext<T>>())
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    let subcontext = locator.get::<Subcontext<T>>().expect("the subcontext");
    (locator, subcontext)
}

#[test]
fn what_a_run_made_whose_destructor_panics_is_a_release_that_failed() {
    let per_run = || module![make::<Explosive>().from(|| Explosive)];
    let (_app, runs) = requests::<Explosive>(module![make_subcontext::<Explosive>(per_run())]);
    for outcome in [runs.run(|_| ()), block_on(runs.run_async(|_| async {}))] {
        let Err(Error::Release(errors)) = outcome else {
            panic!("the run reported nothing")
        };
        assert_eq!(errors.0.len(), 1);
        assert_eq!(errors.0[0].key, DIKey::of::<Explosive>());
    }
}

/// A value that says when it is destroyed.
struct Traced(Journal, &'static str);

impl Drop for Traced {
    fn drop(&mut self) {
        self.0.write(format!("drop {}", self.1));
    }
}

#[test]
fn a_run_lets_go_of_what_it_made_before_it_releases_what_that_was_made_from() {
    let journal = Journal::new();
    let (j1, j2) = (journal.clone(), journal.clone());
    let per_run = module![
        make::<&'static str>().from(move || resource(&j1, "session")),
        make::<Traced>().from(move |_: &&'static str| Traced(j2.clone(), "answer")),
    ];
    let (_app, runs) = requests::<Traced>(module![make_subcontext::<Traced>(per_run)]);
    runs.run(|_| ()).expect("a run");
    assert_eq!(journal.take(), ["drop answer", "close session"]);
}

#[test]
fn what_a_run_extracted_is_released_and_let_go_of_before_the_components_it_was_made_from() {
    let journal = Journal::new();
    let (j1, j2, j3) = (journal.clone(), journal.clone(), journal.clone());
    let per_run = module![make::<&'static str>().from(move || resource(&j1, "session"))];
    let extract = move |_: &&'static str| {
        let journal = j3.clone();
        Lifecycle::new(Traced(j2.clone(), "answer"), move || {
            journal.write("release answer")
        })
    };
    let (_app, runs) = requests::<Traced>(module![
        make_subcontext::<Traced>(per_run).extract_with(extract)
    ]);
    runs.run(|_| ()).expect("a run");
    assert_eq!(
        journal.take(),
        ["release answer", "drop answer", "close session"]
    );
}
