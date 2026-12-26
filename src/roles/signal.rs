//! The requests to stop: [`Interrupt`] from outside, [`ShutdownInitiator`] from inside.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use crate::component::BoxError;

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

    /// Sets the flag and wakes everything that waits. Returns whether this call set it.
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
        for (_, waker) in wakers {
            waker.wake();
        }
        for follower in followers.iter().filter_map(Weak::upgrade) {
            follower.set();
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
    fn poll_set(&self, id: &mut Option<u64>, waker: &Waker) -> Poll<()> {
        let mut state = self.lock();
        if state.set {
            return Poll::Ready(());
        }
        match *id {
            Some(id) => {
                if let Some(entry) = state.wakers.iter_mut().find(|(i, _)| *i == id) {
                    entry.1.clone_from(waker);
                } else {
                    state.wakers.push((id, waker.clone()));
                }
            }
            None => {
                let new = state.next_waiter;
                state.next_waiter += 1;
                state.wakers.push((new, waker.clone()));
                *id = Some(new);
            }
        }
        Poll::Pending
    }

    fn forget(&self, id: u64) {
        self.lock().wakers.retain(|(i, _)| *i != id);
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

/// A request to stop that comes from outside the application: a signal, or the code that called
/// [`App::run`](super::App::run).
///
/// It is a cloneable handle; all clones are the same request. Once requested it stays requested.
/// The launcher makes it available as a component, so that a worker thread of a service can
/// sleep with [`Interrupt::wait_timeout`] and wake at once when the application is asked to
/// stop.
///
/// ```
/// use std::time::Duration;
/// use drist::roles::Interrupt;
///
/// let interrupt = Interrupt::new();
/// let worker = {
///     let interrupt = interrupt.clone();
///     std::thread::spawn(move || {
///         let mut rounds = 0;
///         while !interrupt.wait_timeout(Duration::from_millis(10)) {
///             rounds += 1;
///         }
///         rounds
///     })
/// };
/// interrupt.request();
/// let _rounds = worker.join().unwrap();
/// assert!(interrupt.is_requested());
/// ```
#[derive(Clone)]
pub struct Interrupt {
    latch: Arc<Latch>,
}

impl Interrupt {
    /// A request that has not been made yet.
    pub fn new() -> Interrupt {
        Interrupt {
            latch: Latch::new(),
        }
    }

    /// Makes the request. Later calls change nothing.
    pub fn request(&self) {
        self.latch.set();
    }

    /// Whether the request was made.
    pub fn is_requested(&self) -> bool {
        self.latch.is_set()
    }

    /// Blocks the thread until the request is made.
    pub fn wait(&self) {
        self.latch.wait();
    }

    /// Blocks the thread until the request is made or the time is up; returns whether it was
    /// made.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        self.latch.wait_timeout(timeout)
    }

    /// A future that is ready once the request was made. It needs no particular runtime: the
    /// request wakes it.
    pub fn requested(&self) -> impl Future<Output = ()> + Send + 'static {
        LatchFuture::new(Arc::clone(&self.latch))
    }

    pub(crate) fn latch(&self) -> &Arc<Latch> {
        &self.latch
    }
}

impl Default for Interrupt {
    fn default() -> Interrupt {
        Interrupt::new()
    }
}

impl fmt::Debug for Interrupt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Interrupt")
            .field("requested", &self.is_requested())
            .finish()
    }
}

struct ShutdownState {
    latch: Arc<Latch>,
    cause: Mutex<Option<BoxError>>,
}

/// Ends the application from the inside. The launcher makes it available as a component.
///
/// It is a cloneable handle; all clones belong to one launch. [`ShutdownInitiator::initiate`]
/// asks the application to stop as a signal does, and the launch succeeds;
/// [`ShutdownInitiator::fail`] asks it to stop and makes the cause the error of the launch
/// ([`LaunchFailure::Shutdown`](super::LaunchFailure::Shutdown)). Only the first call counts,
/// and neither waits for the application to stop.
#[derive(Clone)]
pub struct ShutdownInitiator {
    state: Arc<ShutdownState>,
}

impl ShutdownInitiator {
    pub(crate) fn new() -> ShutdownInitiator {
        ShutdownInitiator {
            state: Arc::new(ShutdownState {
                latch: Latch::new(),
                cause: Mutex::new(None),
            }),
        }
    }

    fn end(&self, cause: Option<BoxError>) {
        let mut slot = self
            .state
            .cause
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.state.latch.is_set() {
            return;
        }
        *slot = cause;
        drop(slot);
        self.state.latch.set();
    }

    /// Asks the application to stop: the launcher stops waiting, stops the services and
    /// releases everything. The launch succeeds unless something else fails.
    pub fn initiate(&self) {
        self.end(None);
    }

    /// Asks the application to stop, as [`ShutdownInitiator::initiate`] does, and makes `cause`
    /// the error of the launch.
    pub fn fail(&self, cause: impl Into<BoxError>) {
        self.end(Some(cause.into()));
    }

    /// Whether the application was asked to stop through this handle.
    pub fn is_initiated(&self) -> bool {
        self.state.latch.is_set()
    }

    pub(crate) fn latch(&self) -> &Arc<Latch> {
        &self.state.latch
    }

    /// Takes the cause given to [`ShutdownInitiator::fail`], if there was one.
    pub(crate) fn take_cause(&self) -> Option<BoxError> {
        self.state
            .cause
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl fmt::Debug for ShutdownInitiator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShutdownInitiator")
            .field("initiated", &self.is_initiated())
            .finish()
    }
}
