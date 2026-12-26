//! The requests to stop: [`Interrupt`] from outside, [`ShutdownInitiator`] from inside.

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::component::BoxError;
use crate::latch::{Latch, LatchFuture};

/// A request to stop that comes from outside the application: a signal, or the code that called
/// [`App::run`](super::App::run).
///
/// It is a cloneable handle; all clones are the same request. Once requested it stays requested.
/// The launcher makes the interrupt of the launch available as a component, which tells that a
/// stop was requested from outside. It is not requested when the application ends otherwise,
/// through the [`ShutdownInitiator`], a failure or
/// [`RunOptions::exit_immediately`](super::RunOptions::exit_immediately), so a service ends its
/// own threads in its [`Stop`](super::Stop). An `Interrupt::new()` of its own serves for that, as
/// here: a worker sleeps with [`Interrupt::wait_timeout`] and wakes at once when the stop
/// requests it.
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
    decision: Mutex<Decision>,
}

/// Whether a call has counted yet, and the cause it gave.
#[derive(Default)]
struct Decision {
    made: bool,
    cause: Option<BoxError>,
}

/// Ends the application from the inside. The launcher makes it available as a component.
///
/// It is a cloneable handle; all clones belong to one launch. [`ShutdownInitiator::initiate`]
/// asks the application to stop, and the launch succeeds; [`ShutdownInitiator::fail`] asks it to
/// stop and makes the cause the error of the launch
/// ([`LaunchFailure::Shutdown`](super::LaunchFailure::Shutdown)). Only the first call counts,
/// and neither waits for the application to stop.
///
/// The request takes effect where the launcher waits for a request to stop: it stops waiting,
/// stops the services in the reverse order of their start and releases what was acquired. Made
/// earlier, while components are constructed, while tasks run or while services start, it ends
/// none of that: the remaining tasks run and the remaining services start, and then the
/// launcher stops them without waiting. A launch without services ends after its tasks, as it
/// always does. In this it differs from an [`Interrupt`], which keeps the next task from running
/// and the next service from starting. Made while the services stop or what was acquired is
/// released, it changes nothing, but the cause given to `fail` is still reported.
#[derive(Clone)]
pub struct ShutdownInitiator {
    state: Arc<ShutdownState>,
}

impl ShutdownInitiator {
    pub(crate) fn new() -> ShutdownInitiator {
        ShutdownInitiator {
            state: Arc::new(ShutdownState {
                latch: Latch::new(),
                decision: Mutex::new(Decision::default()),
            }),
        }
    }

    fn end(&self, cause: Option<BoxError>) {
        {
            let mut decision = self
                .state
                .decision
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if decision.made {
                return;
            }
            decision.made = true;
            decision.cause = cause;
        }
        // outside the lock: what wakes up may ask for the cause at once
        self.state.latch.set();
    }

    /// Asks the application to stop: where the launcher waits, or as soon as it gets there, it
    /// stops the services and releases everything; tasks and starts of services that come before
    /// still run (see [`ShutdownInitiator`]). The launch succeeds unless something else fails.
    pub fn initiate(&self) {
        self.end(None);
    }

    /// Asks the application to stop, as and when [`ShutdownInitiator::initiate`] does, and makes
    /// `cause` the error of the launch, listed after its other failures whenever it is called.
    pub fn fail(&self, cause: impl Into<BoxError>) {
        self.end(Some(cause.into()));
    }

    /// Whether the application was asked to stop through this handle.
    pub fn is_initiated(&self) -> bool {
        // the decision, not the latch: the latch is set after the first caller has decided
        self.state
            .decision
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .made
    }

    pub(crate) fn latch(&self) -> &Arc<Latch> {
        &self.state.latch
    }

    /// Takes the cause given to [`ShutdownInitiator::fail`], if there was one.
    pub(crate) fn take_cause(&self) -> Option<BoxError> {
        self.state
            .decision
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cause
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
