//! How the launcher calls roles: in place or awaited, with a panic turned into the failure of
//! the role.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::cli::EntrypointArgs;
use crate::component::BoxError;
use crate::error::PanicError;

use super::role::{RoleFuture, ServiceImpl, TaskImpl};

const SYNC_REFUSES_ASYNC: &str =
    "invariant: a synchronous launch refuses asynchronous roles before it constructs anything";

/// Calls a function of a role; a panic is its failure.
pub(crate) fn guarded<T>(function: impl FnOnce() -> Result<T, BoxError>) -> Result<T, BoxError> {
    catch_unwind(AssertUnwindSafe(function))
        .unwrap_or_else(|payload| Err(Box::new(PanicError::new(payload))))
}

/// Awaits a future of a role; a panic, when it is made, polled or dropped after it completed or
/// panicked, is its failure.
async fn awaited<'a, T>(
    make: impl FnOnce() -> RoleFuture<'a, Result<T, BoxError>>,
) -> Result<T, BoxError> {
    match catch_unwind(AssertUnwindSafe(make)) {
        Ok(future) => {
            CatchPanic {
                future: Some(future),
            }
            .await
        }
        Err(payload) => Err(Box::new(PanicError::new(payload))),
    }
}

/// `None` once the future completed or panicked, and was dropped.
struct CatchPanic<'a, T> {
    future: Option<RoleFuture<'a, Result<T, BoxError>>>,
}

impl<T> Future for CatchPanic<'_, T> {
    type Output = Result<T, BoxError>;
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let slot = &mut self.future;
        let polled = catch_unwind(AssertUnwindSafe(|| {
            let future = slot
                .as_mut()
                .expect("invariant: a completed future of a role is not polled again");
            let poll = future.as_mut().poll(context);
            if poll.is_ready() {
                *slot = None;
            }
            poll
        }));
        match polled {
            Ok(poll) => poll,
            Err(payload) => {
                // the first panic is the failure; one of dropping what panicked adds nothing
                let _ = catch_unwind(AssertUnwindSafe(|| *slot = None));
                Poll::Ready(Err(Box::new(PanicError::new(payload))))
            }
        }
    }
}

pub(crate) type StopFn = Box<dyn FnOnce() -> Result<(), BoxError> + Send>;
type AsyncStopFn = Box<dyn FnOnce() -> RoleFuture<'static, Result<(), BoxError>> + Send>;

/// What stops a started service, in either form.
pub(crate) enum Stopper {
    Sync(StopFn),
    Async(AsyncStopFn),
}

/// The services that run, and what stops them, in the order of their start. Dropped before they
/// were stopped, as when the future of a launch is dropped, it stops those whose stops are
/// synchronous, in reverse order.
pub(crate) struct Running {
    pub services: Vec<(String, Stopper)>,
}

impl Running {
    pub fn new() -> Running {
        Running {
            services: Vec::new(),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        while let Some((_, stopper)) = self.services.pop() {
            if let Stopper::Sync(stop) = stopper {
                // an abandoned launch has nowhere to report a failure
                let _ = stop_sync(stop);
            }
        }
    }
}

pub(crate) fn run_task_sync(task: &TaskImpl, args: &EntrypointArgs) -> Result<(), BoxError> {
    match task {
        TaskImpl::Sync(task) => guarded(|| task.run(args)),
        TaskImpl::Dual(task) => guarded(|| task.run_sync(args)),
        TaskImpl::Async(_) => unreachable!("{SYNC_REFUSES_ASYNC}"),
    }
}

pub(crate) async fn run_task_async(task: &TaskImpl, args: &EntrypointArgs) -> Result<(), BoxError> {
    match task {
        TaskImpl::Sync(task) => guarded(|| task.run(args)),
        TaskImpl::Dual(task) => awaited(|| task.run_async(args)).await,
        TaskImpl::Async(task) => awaited(|| task.run_boxed(args)).await,
    }
}

/// Starts a service; `None` when it has nothing to stop.
pub(crate) fn start_service_sync(
    service: &ServiceImpl,
    args: &EntrypointArgs,
) -> Result<Option<StopFn>, BoxError> {
    let stop = match service {
        ServiceImpl::Sync(service) => guarded(|| service.start(args))?,
        ServiceImpl::Dual(service) => guarded(|| service.start_sync(args))?,
        ServiceImpl::Async(_) => unreachable!("{SYNC_REFUSES_ASYNC}"),
    };
    Ok(stop.into_inner())
}

/// Starts a service; `None` when it has nothing to stop.
pub(crate) async fn start_service_async(
    service: &ServiceImpl,
    args: &EntrypointArgs,
) -> Result<Option<Stopper>, BoxError> {
    Ok(match service {
        ServiceImpl::Sync(service) => guarded(|| service.start(args))?
            .into_inner()
            .map(Stopper::Sync),
        ServiceImpl::Dual(service) => awaited(|| service.start_async(args))
            .await?
            .into_inner()
            .map(Stopper::Async),
        ServiceImpl::Async(service) => awaited(|| service.start_boxed(args))
            .await?
            .into_inner()
            .map(Stopper::Async),
    })
}

pub(crate) fn stop_sync(stop: StopFn) -> Result<(), BoxError> {
    guarded(stop)
}

pub(crate) async fn stop_async(stopper: Stopper) -> Result<(), BoxError> {
    match stopper {
        Stopper::Sync(stop) => guarded(stop),
        Stopper::Async(stop) => awaited(stop).await,
    }
}
