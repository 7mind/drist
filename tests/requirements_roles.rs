//! Requirements of the requests to stop that no other test held: the waker that a future gave
//! last is the one woken, and a wait that times out says so.

use std::future::Future;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use drist::roles::Interrupt;

/// A waker that reports every wake on a channel.
struct Reports(Mutex<mpsc::Sender<()>>);

impl Wake for Reports {
    fn wake(self: Arc<Self>) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }
}

fn reporting() -> (Waker, mpsc::Receiver<()>) {
    let (sender, receiver) = mpsc::channel();
    (Waker::from(Arc::new(Reports(Mutex::new(sender)))), receiver)
}

#[test]
fn a_request_wakes_the_waker_of_the_latest_poll() {
    let interrupt = Interrupt::new();
    let mut requested = Box::pin(interrupt.requested());
    let (first, first_wakes) = reporting();
    let (latest, latest_wakes) = reporting();
    assert!(
        requested
            .as_mut()
            .poll(&mut Context::from_waker(&first))
            .is_pending()
    );
    assert!(
        requested
            .as_mut()
            .poll(&mut Context::from_waker(&latest))
            .is_pending()
    );
    interrupt.request();
    assert_eq!(latest_wakes.try_recv(), Ok(()));
    assert!(first_wakes.try_recv().is_err());
}

#[test]
fn a_wait_that_times_out_says_that_nothing_was_requested() {
    let interrupt = Interrupt::new();
    assert!(!interrupt.wait_timeout(Duration::from_millis(1)));
    interrupt.request();
    assert!(interrupt.wait_timeout(Duration::from_millis(1)));
}
