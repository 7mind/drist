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
