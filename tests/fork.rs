//! Background workers as resources: a worker starts with its component, runs until it is asked
//! to stop, and is stopped and joined before what it uses is released.

#[macro_use]
mod support;

use std::sync::Arc;
use std::sync::mpsc;

use drist::{
    DIKey, Fiber, FiberError, Injector, Lifecycle, Module, ProvisioningFailure, ReleaseFailure,
    Roots, StopToken, fork, make, module,
};
use support::Journal;

#[derive(Debug)]
struct Failed(&'static str);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Failed {}

/// What the worker uses: its release must come after the worker has ended.
struct Pool;

fn pool(journal: &Journal) -> drist::Bound<Pool> {
    let journal = journal.clone();
    make::<Pool>().from(move || {
        let journal = journal.clone();
        Lifecycle::new(Pool, move || journal.write("pool closed"))
    })
}

/// A worker that tells when it has started, runs until it is stopped and writes what it does.
fn worker(journal: &Journal, started: &mpsc::Sender<()>) -> drist::Bound<Fiber> {
    let (journal, started) = (journal.clone(), started.clone());
    make::<Fiber>().from(move |_: Arc<Pool>| {
        let (journal, started) = (journal.clone(), started.clone());
        fork(move |stop: StopToken| {
            started.send(()).expect("the test waits for the worker");
            stop.wait();
            journal.write("worker stopped");
        })
    })
}

fn produce(module: &Module) -> drist::Locator {
    let injector = Injector::new();
    let plan = injector
        .plan(module, (), Roots::of::<Fiber>())
        .expect("a plan");
    injector.produce(&plan).expect("a locator")
}

#[test]
fn a_worker_runs_from_construction_until_the_locator_closes() {
    let journal = Journal::new();
    let (started, has_started) = mpsc::channel();
    let module = module![pool(&journal), worker(&journal, &started)];
    let locator = produce(&module);
    has_started
        .recv()
        .expect("the worker starts without being asked");
    let fiber = locator.get::<Fiber>().expect("the handle");
    assert!(!fiber.is_done());
    locator.close().expect("the worker ends well");
    // the worker ended before what it uses was released
    assert_eq!(journal.take(), ["worker stopped", "pool closed"]);
    assert!(fiber.is_done());
    assert!(fiber.wait().is_ok());
}

#[test]
fn every_locator_has_a_worker_of_its_own() {
    let journal = Journal::new();
    let (started, has_started) = mpsc::channel();
    let module = module![pool(&journal), worker(&journal, &started)];
    let (first, second) = (produce(&module), produce(&module));
    has_started.recv().expect("the first worker");
    has_started.recv().expect("the second worker");
    let (a, b) = (
        first.get::<Fiber>().expect("a handle"),
        second.get::<Fiber>().expect("a handle"),
    );
    first.close().expect("the first worker ends well");
    assert!(a.is_done() && !b.is_done());
    second.close().expect("the second worker ends well");
    assert!(b.is_done());
}

#[test]
fn a_worker_that_ends_early_can_be_observed_and_stops_nothing() {
    let module =
        module![make::<Fiber>().from(|| fork(|_: StopToken| Err::<(), Failed>(Failed("gave up"))))];
    let locator = produce(&module);
    let fiber = locator.get::<Fiber>().expect("the handle");
    let outcome = fiber.wait();
    assert!(
        matches!(&outcome, Err(FiberError::Failed(cause)) if cause.to_string() == "gave up"),
        "{outcome:?}"
    );
    // every caller receives the same result
    assert!(matches!(fiber.clone().wait(), Err(FiberError::Failed(_))));
    assert!(fiber.wait_timeout(std::time::Duration::ZERO).is_some());
    // the release reports how the worker ended
    let errors = locator.close().expect_err("the worker failed");
    assert_eq!(errors.0.len(), 1);
    assert_eq!(errors.0[0].key, DIKey::of::<Fiber>());
    let ReleaseFailure::Failed(cause) = &errors.0[0].failure else {
        panic!("{errors}")
    };
    assert!(matches!(
        cause.downcast_ref::<FiberError>(),
        Some(FiberError::Failed(_))
    ));
}

#[test]
fn a_worker_that_panics_is_one_that_failed() {
    let module =
        module![make::<Fiber>().from(|| fork(|_: StopToken| -> () { panic!("worker panicked") }))];
    let locator = produce(&module);
    let fiber = locator.get::<Fiber>().expect("the handle");
    let outcome = fiber.wait();
    assert!(
        matches!(&outcome, Err(FiberError::Panicked(panic)) if panic.message() == "worker panicked"),
        "{outcome:?}"
    );
    assert!(locator.close().is_err());
}

#[test]
fn a_failure_after_the_worker_started_stops_and_joins_it() {
    let journal = Journal::new();
    let (started, has_started) = mpsc::channel();
    let module = module![
        pool(&journal),
        worker(&journal, &started),
        make::<String>().from(|_: &Fiber| Err::<String, Failed>(Failed("constructor"))),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::of::<String>())
        .expect("a plan");
    let error = injector.produce(&plan).expect_err("the constructor fails");
    assert!(
        matches!(&error.failure, ProvisioningFailure::Constructor { key, .. } if *key == DIKey::of::<String>())
    );
    assert!(error.cleanup.is_empty());
    assert_eq!(journal.take(), ["worker stopped", "pool closed"]);
    has_started.recv().expect("the worker had started");
}

#[test]
fn the_end_of_a_worker_can_be_awaited() {
    let (started, has_started) = mpsc::channel();
    let journal = Journal::new();
    let module = module![pool(&journal), worker(&journal, &started)];
    let locator = produce(&module);
    has_started.recv().expect("the worker starts");
    let fiber = locator.get::<Fiber>().expect("the handle");
    let finished = fiber.finished();
    let waiter = std::thread::spawn(move || block_on(finished));
    fiber.cancel();
    fiber.cancel(); // asking twice changes nothing
    assert!(waiter.join().expect("the waiter does not panic").is_ok());
    locator.close().expect("the worker ended well");
}

/// Drives a future on this thread; the thread sleeps until the future is woken.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(output) => return output,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

/// A panic payload whose destructor panics as well.
struct PanicsWhenDropped;

impl Drop for PanicsWhenDropped {
    fn drop(&mut self) {
        panic!("the payload is dropped");
    }
}

#[test]
fn a_worker_whose_panic_carries_a_value_that_panics_when_dropped_has_finished() {
    let lifecycle =
        fork(|_: StopToken| -> () { std::panic::panic_any(PanicsWhenDropped) }).expect("a thread");
    let fiber = lifecycle.into_value();
    let outcome = fiber.wait_timeout(std::time::Duration::from_secs(10));
    assert!(
        matches!(outcome, Some(Err(FiberError::Panicked(_)))),
        "{outcome:?}"
    );
}

/// A waker that asks the worker whether it has finished when it is dropped.
struct AsksWhenDropped(Fiber);

impl std::task::Wake for AsksWhenDropped {
    fn wake(self: Arc<Self>) {
        let _ = self.0.is_done();
    }
}

impl Drop for AsksWhenDropped {
    fn drop(&mut self) {
        let _ = self.0.is_done();
    }
}

#[test]
fn dropping_a_wait_whose_waker_asks_the_worker_does_not_block() {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let fiber = fork(|stop: StopToken| stop.wait())
            .expect("a thread")
            .into_value();
        let mut wait = Box::pin(fiber.finished());
        let waker = std::task::Waker::from(Arc::new(AsksWhenDropped(fiber.clone())));
        let mut context = std::task::Context::from_waker(&waker);
        assert!(wait.as_mut().poll(&mut context).is_pending());
        drop(waker);
        drop(wait);
        fiber.cancel();
        done.send(fiber.wait().is_ok()).expect("the test waits");
    });
    assert_eq!(
        finished.recv_timeout(std::time::Duration::from_secs(10)),
        Ok(true)
    );
}

struct Panics;

impl std::task::Wake for Panics {
    fn wake(self: Arc<Self>) {
        panic!("woken");
    }
}

struct Notifies(mpsc::Sender<()>);

impl std::task::Wake for Notifies {
    fn wake(self: Arc<Self>) {
        let _ = self.0.send(());
    }
}

#[test]
fn a_waker_that_panics_does_not_keep_another_wait_from_being_woken() {
    let fiber = fork(|stop: StopToken| stop.wait())
        .expect("a thread")
        .into_value();
    let (woken, was_woken) = mpsc::channel();
    let mut first = Box::pin(fiber.finished());
    let mut second = Box::pin(fiber.finished());
    let panics = std::task::Waker::from(Arc::new(Panics));
    let notifies = std::task::Waker::from(Arc::new(Notifies(woken)));
    assert!(
        first
            .as_mut()
            .poll(&mut std::task::Context::from_waker(&panics))
            .is_pending()
    );
    assert!(
        second
            .as_mut()
            .poll(&mut std::task::Context::from_waker(&notifies))
            .is_pending()
    );
    fiber.cancel();
    assert!(fiber.wait().is_ok());
    assert_eq!(
        was_woken.recv_timeout(std::time::Duration::from_secs(10)),
        Ok(())
    );
}
