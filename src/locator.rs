//! Locators: the components that one execution of a plan made, and what releases them.

use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::task::{Context, Poll};

use crate::component::{BoxError, BoxFuture, Erased, Release, dispose, unerase};
use crate::error::{LookupError, PanicError, ReleaseError, ReleaseErrors, ReleaseFailure};
use crate::key::DIKey;
use crate::plan::Plan;

/// What a locator undoes when it is closed, in the reverse order of this record.
enum Undo {
    /// The component of a key was made: the locator lets go of it.
    Made(DIKey),
    /// A constructor of a key acquired something: the release runs.
    Acquired(DIKey, Release),
    /// A value that no key of the locator gives, kept until here: the locator lets go of it.
    Held(DIKey, Erased),
}

pub(crate) struct LocatorInner {
    parent: Option<Arc<LocatorInner>>,
    plan: Plan,
    instances: RwLock<HashMap<DIKey, Erased>>,
    undo: Mutex<Vec<Undo>>,
    closed: AtomicBool,
}

impl LocatorInner {
    /// A locator without components of its own; `preset` are components that exist before the
    /// first step.
    pub fn new(
        parent: Option<Arc<LocatorInner>>,
        plan: Plan,
        preset: Vec<(DIKey, Erased)>,
    ) -> LocatorInner {
        LocatorInner {
            parent,
            plan,
            instances: RwLock::new(preset.into_iter().collect()),
            undo: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Looks a component up here and then in the parents.
    pub fn find(&self, key: &DIKey) -> Option<Erased> {
        let mut at = Some(self);
        while let Some(locator) = at {
            let instances = locator
                .instances
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(found) = instances.get(key) {
                return Some(Arc::clone(found));
            }
            at = locator.parent.as_deref();
        }
        None
    }

    /// The number of entries in the record of what to undo: a step that is about to run notes
    /// it, so that the component it makes is let go of after what the step acquired is
    /// released.
    pub fn mark(&self) -> usize {
        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Records what a constructor of a key acquired.
    pub fn acquired(&self, key: DIKey, release: Release) {
        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Undo::Acquired(key, release));
    }

    /// Keeps a value that is made from the components of the locator and that no key of the
    /// locator gives: what a run of a subcontext extracted. It is let go of when the locator is
    /// closed, after what is recorded later and before what was recorded earlier; a destructor
    /// that panics is reported for `key`.
    pub fn held(&self, key: DIKey, value: Erased) {
        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Undo::Held(key, value));
    }

    /// Makes the component of a key available. `mark` is what [`LocatorInner::mark`] returned
    /// before the step ran.
    pub fn made(&self, key: DIKey, component: Erased, mark: usize) {
        self.instances
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone(), component);
        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mark, Undo::Made(key));
    }

    fn keys(&self) -> Vec<DIKey> {
        let undo = self.undo.lock().unwrap_or_else(PoisonError::into_inner);
        undo.iter()
            .filter_map(|entry| match entry {
                Undo::Made(key) => Some(key.clone()),
                Undo::Acquired(..) | Undo::Held(..) => None,
            })
            .collect()
    }

    /// Whether this locator or one of its parents was closed.
    fn any_closed(&self) -> bool {
        let mut at = Some(self);
        while let Some(locator) = at {
            if locator.is_closed() {
                return true;
            }
            at = locator.parent.as_deref();
        }
        false
    }

    /// Takes the next thing to undo, the latest first. Closing takes one entry at a time, so
    /// that a close that is abandoned halfway, because its future was dropped, leaves the rest
    /// to the close that follows it.
    fn next_undo(&self) -> Option<Undo> {
        self.closed.store(true, Ordering::SeqCst);
        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
    }

    fn let_go(&self, key: &DIKey) -> Result<(), BoxError> {
        let component = self
            .instances
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
        let_go_of(component)
    }

    /// What was preset and what a failed step left behind goes last. A destructor that panics
    /// is a release that failed, as for the components that were made.
    fn let_go_of_the_rest(&self, errors: &mut Vec<ReleaseError>) {
        let rest = std::mem::take(
            &mut *self
                .instances
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for (key, component) in rest {
            if let Err(cause) = let_go_of(component) {
                errors.push(ReleaseError {
                    key,
                    failure: ReleaseFailure::Failed(cause),
                });
            }
        }
    }

    /// Releases everything in the reverse order of acquisition. An asynchronous release cannot
    /// run here and is reported.
    pub fn close_sync(&self) -> Vec<ReleaseError> {
        let mut errors = Vec::new();
        while let Some(entry) = self.next_undo() {
            let (key, outcome) = match entry {
                Undo::Made(key) => {
                    let outcome = self.let_go(&key);
                    (key, outcome.map_err(ReleaseFailure::Failed))
                }
                Undo::Held(key, value) => {
                    let outcome = let_go_of(value);
                    (key, outcome.map_err(ReleaseFailure::Failed))
                }
                Undo::Acquired(key, Release::Sync(release)) => {
                    (key, guarded(release).map_err(ReleaseFailure::Failed))
                }
                Undo::Acquired(key, Release::Async(release)) => {
                    // what the skipped release captured goes now, and the releases before it
                    // still run
                    dispose(release);
                    (key, Err(ReleaseFailure::NeedsAsync))
                }
            };
            if let Err(failure) = outcome {
                errors.push(ReleaseError { key, failure });
            }
        }
        self.let_go_of_the_rest(&mut errors);
        errors
    }

    /// Releases everything in the reverse order of acquisition, awaiting the asynchronous
    /// releases. If the future is dropped before it ends, the release that was being awaited
    /// is abandoned and the rest is left to the next close, which the drop of the locator is.
    pub async fn close_async(&self) -> Vec<ReleaseError> {
        let mut errors = Vec::new();
        while let Some(entry) = self.next_undo() {
            let (key, outcome) = match entry {
                Undo::Made(key) => {
                    let outcome = self.let_go(&key);
                    (key, outcome)
                }
                Undo::Held(key, value) => {
                    let outcome = let_go_of(value);
                    (key, outcome)
                }
                Undo::Acquired(key, Release::Sync(release)) => (key, guarded(release)),
                Undo::Acquired(key, Release::Async(release)) => {
                    let outcome = match guarded_value(release) {
                        Ok(future) => Guarded { future }.await,
                        Err(panic) => Err(panic),
                    };
                    (key, outcome)
                }
            };
            if let Err(cause) = outcome {
                errors.push(ReleaseError {
                    key,
                    failure: ReleaseFailure::Failed(cause),
                });
            }
        }
        self.let_go_of_the_rest(&mut errors);
        errors
    }
}

/// Drops the locator's handle to a value. A destructor that runs because the handle was the last
/// one and panics is a release that failed.
fn let_go_of<T>(value: T) -> Result<(), BoxError> {
    guarded(move || {
        drop(value);
        Ok(())
    })
}

/// Runs a release so that its panic is its failure: the releases after it still run.
fn guarded(release: impl FnOnce() -> Result<(), BoxError>) -> Result<(), BoxError> {
    guarded_value(release)?
}

fn guarded_value<T>(function: impl FnOnce() -> T) -> Result<T, BoxError> {
    catch_unwind(AssertUnwindSafe(function))
        .map_err(|payload| Box::new(PanicError::new(payload)) as BoxError)
}

/// The future of a release, with a panic turned into its failure.
struct Guarded {
    future: BoxFuture<Result<(), BoxError>>,
}

impl Future for Guarded {
    type Output = Result<(), BoxError>;
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let future = self.future.as_mut();
        match catch_unwind(AssertUnwindSafe(|| future.poll(context))) {
            Ok(poll) => poll,
            Err(payload) => Poll::Ready(Err(Box::new(PanicError::new(payload)))),
        }
    }
}

/// The components that one execution of a plan made, and what must be released when they are no
/// longer needed.
///
/// A locator gives components by key and owns them: closing it, or dropping it, releases what
/// the constructors acquired and lets go of the components, in the reverse order of
/// construction. A component is a shared handle, so one that is still held elsewhere lives on
/// until the last handle is gone; what was acquired for it is released all the same.
///
/// A locator does not change after it was produced, and its components may be read from
/// several threads at once.
pub struct Locator {
    inner: Arc<LocatorInner>,
}

impl Locator {
    pub(crate) fn new(inner: Arc<LocatorInner>) -> Locator {
        Locator { inner }
    }

    pub(crate) fn inner(&self) -> &Arc<LocatorInner> {
        &self.inner
    }

    pub(crate) fn lookup(&self, key: &DIKey) -> Result<Erased, LookupError> {
        self.inner.find(key).ok_or_else(|| {
            if self.inner.any_closed() {
                LookupError::Closed
            } else {
                LookupError::NoInstance(key.clone())
            }
        })
    }

    /// The component of the unnamed key of `T`: one that this locator made or one of its
    /// parents.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, LookupError> {
        self.lookup(&DIKey::of::<T>())
            .map(|component| Arc::clone(unerase::<T>(&component)))
    }

    /// The component of the named key of `T`; see [`Locator::get`].
    pub fn get_named<T: ?Sized + Send + Sync + 'static>(
        &self,
        name: impl Into<Arc<str>>,
    ) -> Result<Arc<T>, LookupError> {
        self.lookup(&DIKey::named::<T>(name))
            .map(|component| Arc::clone(unerase::<T>(&component)))
    }

    /// The component of the unnamed key of `T`, or `None` when there is none.
    pub fn find<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.get::<T>().ok()
    }

    /// The component of the named key of `T`, or `None` when there is none.
    pub fn find_named<T: ?Sized + Send + Sync + 'static>(
        &self,
        name: impl Into<Arc<str>>,
    ) -> Option<Arc<T>> {
        self.get_named::<T>(name).ok()
    }

    /// Whether the locator, or one of its parents, has a component for the key.
    pub fn has(&self, key: &DIKey) -> bool {
        self.lookup(key).is_ok()
    }

    /// The keys of the components this locator made, in the order of their construction. What
    /// it takes from its parent is not listed.
    pub fn keys(&self) -> Vec<DIKey> {
        self.inner.keys()
    }

    /// The plan the locator was produced from.
    pub fn plan(&self) -> &Plan {
        &self.inner.plan
    }

    /// Releases everything the locator acquired and lets go of its components, in the reverse
    /// order of construction. Every release runs, whatever the others return; a release that
    /// panics is one that failed.
    ///
    /// An asynchronous release does not run and is reported: a locator that
    /// [`Injector::produce_async`](crate::Injector::produce_async) made is closed with
    /// [`Locator::close_async`]. Locators that were produced with this one as their parent, and
    /// runs of its subcontexts, must have ended.
    pub fn close(self) -> Result<(), ReleaseErrors> {
        let errors = self.inner.close_sync();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ReleaseErrors(errors))
        }
    }

    /// Releases everything the locator acquired, awaiting the asynchronous releases; see
    /// [`Locator::close`].
    pub async fn close_async(self) -> Result<(), ReleaseErrors> {
        let errors = self.inner.close_async().await;
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ReleaseErrors(errors))
        }
    }
}

impl Drop for Locator {
    fn drop(&mut self) {
        // what a release returns has nowhere to go here; close() reports it
        let _ = self.inner.close_sync();
    }
}

impl std::fmt::Debug for Locator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys: Vec<String> = self.keys().iter().map(DIKey::to_string).collect();
        write!(f, "Locator({})", keys.join(", "))
    }
}
