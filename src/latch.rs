//! A flag that is set once, with everything that can wait for it: what the requests to stop of
//! the launcher and of background workers are made of.

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// A flag that is set once, and what waits for it: threads on a condition variable, futures by
/// their wakers, and other latches that follow it.
pub(crate) struct Latch {
    state: Mutex<LatchState>,
    changed: Condvar,
}

#[derive(Default)]
struct LatchState {
    set: bool,
    next_waiter: u64,
    wakers: Vec<(u64, Waker)>,
    followers: Vec<Weak<Latch>>,
}

impl Latch {
    pub fn new() -> Arc<Latch> {
        Arc::new(Latch {
            state: Mutex::new(LatchState::default()),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, LatchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the flag and wakes everything that waits; a waker that panics does not keep the
    /// others from being woken. Returns whether this call set it.
    pub fn set(&self) -> bool {
        let (wakers, followers) = {
            let mut state = self.lock();
            if state.set {
                return false;
            }
            state.set = true;
            (
                std::mem::take(&mut state.wakers),
                std::mem::take(&mut state.followers),
            )
        };
        self.changed.notify_all();
        for follower in followers.iter().filter_map(Weak::upgrade) {
            follower.set();
        }
        for (_, waker) in wakers {
            // the panic of a waker belongs to its executor; the others are woken all the same
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| waker.wake())) {
                dispose(payload);
            }
        }
        true
    }

    pub fn is_set(&self) -> bool {
        self.lock().set
    }

    /// Makes `follower` set when this latch is set; at once if it is set already.
    pub fn forward_to(&self, follower: &Arc<Latch>) {
        let mut state = self.lock();
        if state.set {
            drop(state);
            follower.set();
            return;
        }
        state.followers.retain(|f| f.strong_count() > 0);
        state.followers.push(Arc::downgrade(follower));
    }

    /// Blocks the thread until the flag is set.
    pub fn wait(&self) {
        let state = self.lock();
        let _set = self
            .changed
            .wait_while(state, |s| !s.set)
            .unwrap_or_else(PoisonError::into_inner);
    }

    /// Blocks the thread until the flag is set or the time is up; returns whether it is set.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        let mut state = self.lock();
        while !state.set {
            let left = match deadline {
                Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                    Some(left) if !left.is_zero() => left,
                    _ => return false,
                },
                // a timeout beyond what the clock can represent is no timeout
                None => Duration::MAX,
            };
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Polls for the flag on behalf of the waiter `id`, registering its waker if the flag is not
    /// set yet.
    ///
    /// Cloning and dropping a waker run code of the executor, which may come back to this
    /// latch, so neither happens while the lock is held.
    fn poll_set(&self, id: &mut Option<u64>, waker: &Waker) -> Poll<()> {
        let waker = waker.clone();
        let mut state = self.lock();
        if state.set {
            drop(state);
            return Poll::Ready(());
        }
        let replaced = match *id {
            Some(id) => match state.wakers.iter_mut().find(|(i, _)| *i == id) {
                Some(entry) => Some(std::mem::replace(&mut entry.1, waker)),
                None => {
                    state.wakers.push((id, waker));
                    None
                }
            },
            None => {
                let new = state.next_waiter;
                state.next_waiter += 1;
                state.wakers.push((new, waker));
                *id = Some(new);
                None
            }
        };
        drop(state);
        drop(replaced);
        Poll::Pending
    }

    fn forget(&self, id: u64) {
        let mut state = self.lock();
        let forgotten = state
            .wakers
            .iter()
            .position(|(i, _)| *i == id)
            .map(|at| state.wakers.swap_remove(at));
        drop(state);
        drop(forgotten);
    }
}

/// Drops the payload of a caught panic. Its destructor may panic as well; what that panic carries
/// is forgotten rather than dropped, so that no panic leaves here.
fn dispose(payload: Box<dyn Any + Send>) {
    if let Err(again) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(again);
    }
}

/// The future that is ready once a latch is set.
pub(crate) struct LatchFuture {
    latch: Arc<Latch>,
    id: Option<u64>,
}

impl LatchFuture {
    pub fn new(latch: Arc<Latch>) -> LatchFuture {
        LatchFuture { latch, id: None }
    }
}

impl Future for LatchFuture {
    type Output = ();
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        this.latch.poll_set(&mut this.id, context.waker())
    }
}

impl Drop for LatchFuture {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.latch.forget(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Latch;

    #[test]
    fn a_follower_is_set_when_the_latch_is_set() {
        let (latch, follower) = (Latch::new(), Latch::new());
        latch.forward_to(&follower);
        assert!(!follower.is_set());
        latch.set();
        assert!(follower.is_set());
    }

    #[test]
    fn a_follower_of_a_latch_that_is_set_is_set_at_once() {
        let (latch, follower) = (Latch::new(), Latch::new());
        latch.set();
        latch.forward_to(&follower);
        assert!(follower.is_set());
    }
}
