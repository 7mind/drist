//! Background workers as resources.

use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::component::{Lifecycle, ReleaseResult};
use crate::error::PanicError;
use crate::latch::{Latch, LatchFuture};

/// The request to stop that a worker started by [`fork`] receives.
///
/// A worker checks it between pieces of work, or sleeps on it so that it wakes at once when it
/// is asked to stop:
///
/// ```
/// use std::time::Duration;
/// use drist::StopToken;
///
/// fn refresh_until(stop: StopToken) {
///     while !stop.wait_timeout(Duration::from_secs(60)) {
///         // refresh
///     }
/// }
/// # let _ = refresh_until;
/// ```
#[derive(Clone)]
pub struct StopToken {
    latch: Arc<Latch>,
}

impl StopToken {
    /// Whether the worker was asked to stop.
    pub fn is_stopped(&self) -> bool {
        self.latch.is_set()
    }

    /// Blocks the thread until the worker is asked to stop.
    pub fn wait(&self) {
        self.latch.wait();
    }

    /// Blocks the thread until the worker is asked to stop or the time is up; returns whether
    /// it was asked to stop.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        self.latch.wait_timeout(timeout)
    }
}

impl fmt::Debug for StopToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StopToken")
            .field("stopped", &self.is_stopped())
            .finish()
    }
}

/// How a worker started by [`fork`] ended, when it did not end well.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum FiberError {
    /// The worker returned an error.
    Failed(Arc<dyn std::error::Error + Send + Sync>),
    /// The worker panicked.
    Panicked(Arc<PanicError>),
}

impl fmt::Display for FiberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FiberError::Failed(cause) => write!(f, "the worker failed: {cause}"),
            FiberError::Panicked(panic) => write!(f, "the worker panicked: {}", panic.message()),
        }
    }
}

impl std::error::Error for FiberError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FiberError::Failed(cause) => Some(&**cause),
            FiberError::Panicked(panic) => Some(&**panic),
        }
    }
}

struct FiberState {
    stop: Arc<Latch>,
    done: Arc<Latch>,
    /// How the worker ended; set before `done`.
    outcome: Mutex<Option<Result<(), FiberError>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl FiberState {
    fn outcome(&self) -> Result<(), FiberError> {
        self.outcome
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect("invariant: the outcome of a worker is set before it is done")
    }
}

/// The handle of one worker thread started by [`fork`]. It is a cloneable handle, and its
/// methods may be called from any thread, also while the locator that owns the worker releases
/// it.
#[derive(Clone)]
pub struct Fiber {
    state: Arc<FiberState>,
}

impl Fiber {
    /// Asks the worker to stop. It does not wait and may be called repeatedly.
    pub fn cancel(&self) {
        self.state.stop.set();
    }

    /// Whether the worker has finished.
    pub fn is_done(&self) -> bool {
        self.state.done.is_set()
    }

    /// Blocks the thread until the worker has finished and tells how it ended. Every caller
    /// receives the same result. Called from the worker itself it would never return.
    pub fn wait(&self) -> Result<(), FiberError> {
        self.state.done.wait();
        self.state.outcome()
    }

    /// Blocks the thread until the worker has finished or the time is up; `None` when the time
    /// is up.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<Result<(), FiberError>> {
        self.state
            .done
            .wait_timeout(timeout)
            .then(|| self.state.outcome())
    }

    /// A future that is ready when the worker has finished, with how it ended. It needs no
    /// particular runtime.
    pub fn finished(&self) -> impl Future<Output = Result<(), FiberError>> + Send + 'static {
        let state = Arc::clone(&self.state);
        async move {
            LatchFuture::new(Arc::clone(&state.done)).await;
            state.outcome()
        }
    }

    /// Stops the worker and waits until its thread has ended.
    fn stop_and_join(&self) -> Result<(), FiberError> {
        self.cancel();
        let outcome = self.wait();
        let thread = self
            .state
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            // the worker caught its own panic, so joining cannot fail for that reason
            let _ = thread.join();
        }
        outcome
    }
}

impl fmt::Debug for Fiber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fiber")
            .field("cancelled", &self.state.stop.is_set())
            .field("done", &self.is_done())
            .finish()
    }
}

/// The name of the threads that [`fork`] starts.
const WORKER_THREAD: &str = "drist-worker";

/// Starts `run` on a new thread and makes the worker a resource: a constructor returns what
/// this returns, and the locator stops the worker when it is closed.
///
/// ```
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicUsize, Ordering};
/// use std::time::Duration;
/// use drist::{fork, make, module, Fiber, Injector, StopToken};
///
/// struct Index { refreshed: AtomicUsize }
///
/// impl Index {
///     fn refresh_until(&self, stop: StopToken) {
///         while !stop.wait_timeout(Duration::from_millis(1)) {
///             self.refreshed.fetch_add(1, Ordering::SeqCst);
///         }
///     }
/// }
///
/// let app = module![
///     make::<Index>().from(|| Index { refreshed: AtomicUsize::new(0) }),
///     make::<Fiber>().named("refresh").from(|index: Arc<Index>| fork(move |stop| index.refresh_until(stop))),
/// ];
///
/// let injector = Injector::new();
/// let plan = injector.plan(&app, (), drist::Roots::named::<Fiber>("refresh").and::<Index>())?;
/// let locator = injector.produce(&plan)?;
/// let worker = locator.get_named::<Fiber>("refresh")?;
/// assert!(!worker.is_done());
/// locator.close()?;                 // asks the worker to stop and waits for it
/// assert!(worker.is_done());
/// # Ok::<(), drist::Error>(())
/// ```
///
/// The worker starts when the component is constructed, which is before the dependents of the
/// component are. Construction does not wait for the worker to be ready, and a worker that
/// ends does not stop the application: [`Fiber::is_done`], [`Fiber::wait`] and
/// [`Fiber::finished`] observe it, and the application decides.
///
/// The release asks the worker to stop and waits for its thread to end, so that nothing the
/// worker uses is released while it runs. The worker has to cooperate: it returns once its
/// [`StopToken`] says so, and the release waits however long that takes. The release reports
/// how the worker ended: an error it returned, or its panic, as a [`FiberError`].
///
/// `run` returns nothing or a `Result`. The error of `fork` itself is that of the operating
/// system when it cannot start a thread; a constructor returns it as it is.
///
/// This is for work on a thread. An asynchronous task belongs to the runtime of the
/// application: a constructor spawns it there and returns an
/// [`AsyncLifecycle`](crate::AsyncLifecycle) whose release stops it and awaits its end.
pub fn fork<F, R>(run: F) -> std::io::Result<Lifecycle<Fiber>>
where
    F: FnOnce(StopToken) -> R + Send + 'static,
    R: ReleaseResult,
{
    let state = Arc::new(FiberState {
        stop: Latch::new(),
        done: Latch::new(),
        outcome: Mutex::new(None),
        thread: Mutex::new(None),
    });
    let worker = Arc::clone(&state);
    let token = StopToken {
        latch: Arc::clone(&state.stop),
    };
    let thread = std::thread::Builder::new()
        .name(WORKER_THREAD.to_string())
        .spawn(move || {
            let outcome = match catch_unwind(AssertUnwindSafe(move || run(token).into_result())) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(cause)) => Err(FiberError::Failed(Arc::from(cause))),
                Err(panic) => Err(FiberError::Panicked(Arc::new(PanicError::new(panic)))),
            };
            *worker
                .outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            worker.done.set();
        })?;
    *state.thread.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
    let fiber = Fiber { state };
    let released = fiber.clone();
    Ok(Lifecycle::new(fiber, move || released.stop_and_join()))
}
