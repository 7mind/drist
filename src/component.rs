//! Components: how they are kept, what a constructor may return, and how a resource is
//! released.

use std::any::Any;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use crate::functoid::Functoid;

/// The error of a constructor, a release function or a role: any error that can cross threads.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// A future that can be sent to another thread.
pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A component without its type: an `Arc<K>` for the type `K` of its key.
pub(crate) type Erased = Arc<dyn Any + Send + Sync>;

pub(crate) fn erase<K: ?Sized + Send + Sync + 'static>(component: Arc<K>) -> Erased {
    Arc::new(component)
}

/// Drops a value of the application while the library cleans up. A panic of its destructor
/// stays here, and what that panic carries is forgotten, not dropped: its destructor could
/// panic as well.
pub(crate) fn dispose<T>(value: T) {
    if let Err(payload) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(value)))
    {
        std::mem::forget(payload);
    }
}

/// The component as the type of its key. The planner selects bindings by key and a binding
/// produces the type of its key, so a mismatch is a defect of the library.
pub(crate) fn unerase<K: ?Sized + Send + Sync + 'static>(component: &Erased) -> &Arc<K> {
    component.downcast_ref::<Arc<K>>().unwrap_or_else(|| {
        panic!(
            "drist: internal error: a component is not the {} its key says",
            std::any::type_name::<K>()
        )
    })
}

/// Says that the implementation `I` can serve as the trait object `Self`.
///
/// Stable Rust has no way to say "implements" generically, so a trait that is used as a key
/// declares it once, with [`#[drist::interface]`](macro@crate::interface):
///
/// ```
/// use std::sync::Arc;
///
/// #[drist::interface]
/// trait Repository: Send + Sync {
///     fn describe(&self) -> String;
/// }
///
/// struct InMemory;
/// impl Repository for InMemory {
///     fn describe(&self) -> String { "memory".to_string() }
/// }
///
/// // any implementation can now be bound to the key `dyn Repository`
/// let module = drist::module![drist::make::<dyn Repository>().from(|| InMemory)];
/// # let _ = module;
/// ```
///
/// A trait that cannot be marked, such as a trait of another crate, needs no declaration when
/// the constructor itself returns `Arc<dyn Trait>` or `Box<dyn Trait>`.
///
/// It is implemented by the macro and is not meant to be implemented by hand: `upcast` must
/// return the same object, as the trait object.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared as an interface of `{I}`",
    note = "mark the trait with #[drist::interface], or return `Arc<{Self}>` or `Box<{Self}>` from the constructor"
)]
pub trait Interface<I: ?Sized> {
    /// The implementation as the trait object: the same object, not a copy.
    fn upcast(this: Arc<I>) -> Arc<Self>;
}

/// The ways in which the library tells apart what a constructor returns. They are named in
/// error messages of the compiler and are not used otherwise.
#[doc(hidden)]
pub mod markers {
    use std::marker::PhantomData;

    pub struct Direct;
    pub struct Upcast<I: ?Sized>(PhantomData<fn() -> PhantomData<I>>);
    pub struct UpcastArc<I: ?Sized>(PhantomData<fn() -> PhantomData<I>>);
    pub struct UpcastBox<I: ?Sized>(PhantomData<fn() -> PhantomData<I>>);
    pub struct Plain<M>(PhantomData<M>);
    pub struct Managed<M>(PhantomData<M>);
    pub struct ManagedAsync<M>(PhantomData<M>);
    pub struct Fallible<M>(PhantomData<M>);
    pub struct Awaited<M>(PhantomData<M>);
    pub struct IsFunctoid;
    pub struct ByRef;
    pub struct ByArc;
    pub struct Blocking<M>(PhantomData<M>);
    pub struct Awaiting<M>(PhantomData<M>);
}
use markers::*;

/// A value that can become the component of the key `K` without a failure and without waiting:
/// a `K`, an `Arc<K>`, a `Box<K>`, or an implementation of the trait `K` that is marked with
/// [`#[drist::interface]`](macro@crate::interface), also inside an `Arc` or a `Box`.
///
/// When `Arc<T>` implements the trait wherever `T` does, as a forwarding implementation makes
/// it, an `Arc` is an implementation itself and at the same time a shared implementation: a
/// constructor that returns one, be it `Arc<I>` or `Arc<dyn Trait>`, is ambiguous, and the
/// compiler asks for a type. A constructor that returns the implementation by value is not
/// affected. For an `Arc` that exists already, [`Shared`] says how it is meant.
///
/// It is implemented by the library; the parameter `M` only tells the implementations apart. It
/// is not meant to be implemented by hand: an implementation must return the value as the
/// component of `K` itself.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` cannot serve as the component `{K}`",
    note = "it may be a `{K}`, an `Arc<{K}>`, a `Box<{K}>`, or an implementation of a trait marked with #[drist::interface]"
)]
pub trait IntoShared<K: ?Sized, M>: Sized {
    /// The component.
    #[doc(hidden)]
    fn into_shared(self) -> Arc<K>;
}

/// A component that is shared already, as the type of its key and nothing else.
///
/// It is for the one case in which the compiler cannot tell how an `Arc` is meant: the key is
/// a trait object, and `Arc<T>` implements the trait wherever `T` does. An `Arc` is then an
/// implementation of the trait itself, to be shared once more, and at the same time the shared
/// implementation ([`IntoShared`]). `Shared` is only the second:
///
/// ```
/// use std::sync::Arc;
/// use drist::{make, module, Shared};
///
/// #[drist::interface]
/// trait Service: Send + Sync {}
/// impl<T: Service + ?Sized> Service for Arc<T> {}     // the forwarding implementation
///
/// struct Real;
/// impl Service for Real {}
///
/// let existing: Arc<dyn Service> = Arc::new(Real);
/// let definitions = module![
///     make::<dyn Service>().from_value(Shared(existing)),
///     make::<dyn Service>().named("made").from(|| Real),                 // by value: not affected
///     make::<dyn Service>().named("shared").from(|| Shared::<dyn Service>(Arc::new(Real))),
/// ];
/// # assert!(definitions.validate().is_ok());
/// ```
pub struct Shared<K: ?Sized>(pub Arc<K>);

impl<K: ?Sized> From<Shared<K>> for Arc<K> {
    fn from(shared: Shared<K>) -> Arc<K> {
        shared.0
    }
}

impl<K: ?Sized, R: Into<Arc<K>>> IntoShared<K, Direct> for R {
    fn into_shared(self) -> Arc<K> {
        self.into()
    }
}

impl<K: ?Sized + Interface<I>, I> IntoShared<K, Upcast<I>> for I {
    fn into_shared(self) -> Arc<K> {
        K::upcast(Arc::new(self))
    }
}

impl<K: ?Sized + Interface<I>, I: ?Sized> IntoShared<K, UpcastArc<I>> for Arc<I> {
    fn into_shared(self) -> Arc<K> {
        K::upcast(self)
    }
}

impl<K: ?Sized + Interface<I>, I: ?Sized> IntoShared<K, UpcastBox<I>> for Box<I> {
    fn into_shared(self) -> Arc<K> {
        K::upcast(Arc::from(self))
    }
}

/// What releases a resource when the locator that holds it is closed.
pub(crate) enum Release {
    Sync(Box<dyn FnOnce() -> Result<(), BoxError> + Send>),
    Async(Box<dyn FnOnce() -> BoxFuture<Result<(), BoxError>> + Send>),
}

/// What a release function may return: nothing, or a `Result` whose error fails the release.
pub trait ReleaseResult: 'static {
    #[doc(hidden)]
    fn into_result(self) -> Result<(), BoxError>;
}

impl ReleaseResult for () {
    fn into_result(self) -> Result<(), BoxError> {
        Ok(())
    }
}

impl<E: Into<BoxError> + 'static> ReleaseResult for Result<(), E> {
    fn into_result(self) -> Result<(), BoxError> {
        self.map_err(Into::into)
    }
}

/// A value together with what releases it.
///
/// A constructor returns a `Lifecycle` when what it makes must be released explicitly and the
/// destructor of the value does not do it: a registration elsewhere, a flush, a worker to join.
/// The release runs once, when the locator that holds the component is closed or dropped, after
/// everything that depends on the component was released.
///
/// ```
/// use drist::Lifecycle;
///
/// struct Connection { dsn: String }
///
/// fn connect() -> Lifecycle<Connection> {
///     println!("connect");
///     Lifecycle::new(Connection { dsn: "db".to_string() }, || println!("disconnect"))
/// }
/// # let _ = connect().into_value().dsn;
/// ```
///
/// A `Lifecycle` that is dropped before it became a component runs its release: when a
/// constructor fails or panics after it acquired something, nothing is left behind.
/// [`Lifecycle::into_value`] takes the value out without releasing.
///
/// For a release function that takes the component, [`Make::from_resource`](crate::Make::from_resource)
/// is shorter. A release that must be awaited makes an [`AsyncLifecycle`].
pub struct Lifecycle<T> {
    /// `None` only while the lifecycle is being taken apart.
    value: Option<T>,
    release: Option<Box<dyn FnOnce() -> Result<(), BoxError> + Send>>,
}

/// The parts of a [`Lifecycle`]: the value, and what releases it.
pub(crate) type LifecycleParts<T> = (T, Option<Box<dyn FnOnce() -> Result<(), BoxError> + Send>>);

impl<T> Lifecycle<T> {
    /// The value, and the function that releases it. The function returns nothing or a
    /// `Result`.
    pub fn new<R: ReleaseResult>(
        value: T,
        release: impl FnOnce() -> R + Send + 'static,
    ) -> Lifecycle<T> {
        Lifecycle {
            value: Some(value),
            release: Some(Box::new(move || release().into_result())),
        }
    }

    /// A value with nothing to release.
    pub fn pure(value: T) -> Lifecycle<T> {
        Lifecycle {
            value: Some(value),
            release: None,
        }
    }

    fn take_value(&mut self) -> T {
        self.value
            .take()
            .expect("invariant: a lifecycle holds its value until it is taken apart")
    }

    /// Takes the lifecycle apart; the drop that follows releases nothing.
    pub(crate) fn into_parts(mut self) -> LifecycleParts<T> {
        (self.take_value(), self.release.take())
    }

    /// The value, without its release: the caller takes over what the release would have done.
    pub fn into_value(self) -> T {
        self.into_parts().0
    }

    /// The same resource with another value: the release stays. If the function panics, the
    /// release runs before the panic continues.
    pub fn map<U>(mut self, f: impl FnOnce(T) -> U) -> Lifecycle<U> {
        let value = self.take_value();
        // while the function runs, `self` still owns the release and runs it when it is dropped
        let mapped = f(value);
        Lifecycle {
            value: Some(mapped),
            release: self.release.take(),
        }
    }
}

impl<T> Drop for Lifecycle<T> {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            // The value never became a component, so nothing will ask for this release again.
            // What it returns has nowhere to go, and a panic of it must not meet another.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(release)) {
                // an error of the release is a value of the application too
                Ok(returned) => dispose(returned),
                Err(payload) => dispose(payload),
            }
        }
    }
}

/// A value together with an asynchronous function that releases it; see [`Lifecycle`].
///
/// A component that is bound to an `AsyncLifecycle` makes its plan asynchronous: it is produced
/// with [`Injector::produce_async`](crate::Injector::produce_async) and its locator is closed
/// with [`Locator::close_async`](crate::Locator::close_async).
///
/// Unlike a [`Lifecycle`], an `AsyncLifecycle` that is dropped before it became a component
/// loses its release: a release that must be awaited cannot run in a destructor.
pub struct AsyncLifecycle<T> {
    value: T,
    release: Box<dyn FnOnce() -> BoxFuture<Result<(), BoxError>> + Send>,
}

impl<T> AsyncLifecycle<T> {
    /// The value, and the function whose future releases it. The future yields nothing or a
    /// `Result`.
    pub fn new<Fut, R>(
        value: T,
        release: impl FnOnce() -> Fut + Send + 'static,
    ) -> AsyncLifecycle<T>
    where
        Fut: Future<Output = R> + Send + 'static,
        R: ReleaseResult,
    {
        AsyncLifecycle {
            value,
            release: Box::new(move || Box::pin(async move { release().await.into_result() })),
        }
    }

    /// The value, without its release: the caller takes over what the release would have done.
    pub fn into_value(self) -> T {
        self.value
    }

    /// The same resource with another value: the release stays. If the function panics, the
    /// release is lost: an asynchronous release cannot run while a panic is under way.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> AsyncLifecycle<U> {
        AsyncLifecycle {
            value: f(self.value),
            release: self.release,
        }
    }
}

/// A component as a constructor made it, with what releases it.
#[doc(hidden)]
pub struct Made<K: ?Sized> {
    pub(crate) value: Arc<K>,
    pub(crate) release: Option<Release>,
}

/// What became of the result of a constructor: a component, a failure, or a future of either.
#[doc(hidden)]
pub enum Settled<K: ?Sized> {
    Ready(Result<Made<K>, BoxError>),
    Pending(BoxFuture<Result<Made<K>, BoxError>>),
}

/// What a constructor of the component `K` may return:
///
/// | The constructor returns | The component |
/// | --- | --- |
/// | what [`IntoShared`] describes: `K`, `Arc<K>`, `Box<K>`, an implementation of the marked trait `K` | that value |
/// | [`Lifecycle<X>`], [`AsyncLifecycle<X>`] | the value, with its release |
/// | `Result<X, E>` | the value; an error fails provisioning |
/// | a future of any of these | the value, awaited; the binding is asynchronous |
///
/// A constructor of the trait object `K` that returns an `Arc`, where `Arc<T>` implements the
/// trait wherever `T` does, is ambiguous ([`IntoShared`]); it returns the implementation by
/// value, or a [`Shared`].
///
/// It is implemented by the library; the parameter `M` only tells the implementations apart. It
/// is not meant to be implemented by hand: the library relies on `ASYNC` being true exactly when
/// the result or its release needs awaiting, and panics when it is not.
#[diagnostic::on_unimplemented(
    message = "a constructor that returns `{Self}` cannot make the component `{K}`",
    note = "it may return `{K}`, `Arc<{K}>`, `Box<{K}>`, an implementation of a trait marked with #[drist::interface], a `Lifecycle`, a `Result` of one of these, or a future of one of these"
)]
pub trait Outcome<K: ?Sized + Send + Sync + 'static, M>: Sized {
    /// Whether making or releasing the component needs to be awaited.
    #[doc(hidden)]
    const ASYNC: bool;
    #[doc(hidden)]
    fn settle(self) -> Settled<K>;
}

impl<K: ?Sized + Send + Sync + 'static, R: IntoShared<K, M>, M> Outcome<K, Plain<M>> for R {
    const ASYNC: bool = false;
    fn settle(self) -> Settled<K> {
        Settled::Ready(Ok(Made {
            value: self.into_shared(),
            release: None,
        }))
    }
}

impl<K: ?Sized + Send + Sync + 'static, X: IntoShared<K, M>, M> Outcome<K, Managed<M>>
    for Lifecycle<X>
{
    const ASYNC: bool = false;
    fn settle(self) -> Settled<K> {
        // the lifecycle owns its release until the value has become the component
        let (value, release) = self.map(IntoShared::into_shared).into_parts();
        Settled::Ready(Ok(Made {
            value,
            release: release.map(Release::Sync),
        }))
    }
}

impl<K: ?Sized + Send + Sync + 'static, X: IntoShared<K, M>, M> Outcome<K, ManagedAsync<M>>
    for AsyncLifecycle<X>
{
    const ASYNC: bool = true;
    fn settle(self) -> Settled<K> {
        Settled::Ready(Ok(Made {
            value: self.value.into_shared(),
            release: Some(Release::Async(self.release)),
        }))
    }
}

impl<K: ?Sized + Send + Sync + 'static, X: Outcome<K, M>, E: Into<BoxError>, M>
    Outcome<K, Fallible<M>> for Result<X, E>
{
    const ASYNC: bool = X::ASYNC;
    fn settle(self) -> Settled<K> {
        match self {
            Ok(value) => value.settle(),
            Err(error) => Settled::Ready(Err(error.into())),
        }
    }
}

impl<K: ?Sized + Send + Sync + 'static, Fut, M> Outcome<K, Awaited<M>> for Fut
where
    Fut: Future + Send + 'static,
    Fut::Output: Outcome<K, M>,
{
    const ASYNC: bool = true;
    fn settle(self) -> Settled<K> {
        Settled::Pending(Box::pin(async move {
            match Outcome::<K, M>::settle(self.await) {
                Settled::Ready(made) => made,
                Settled::Pending(inner) => inner.await,
            }
        }))
    }
}

/// What the acquiring function of [`Make::from_resource`](crate::Make::from_resource) returns: the
/// value `I`, a `Result` of it, or a future of either.
///
/// It is implemented by the library; the parameter `M` only tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "a function that returns `{Self}` does not acquire a `{I}`",
    note = "it returns the value that the release function receives, a `Result` of it, or a future of either"
)]
pub trait Acquired<I, M>: Sized {
    #[doc(hidden)]
    const ASYNC: bool;
    #[doc(hidden)]
    fn acquired(self) -> AcquiredSettled<I>;
}

#[doc(hidden)]
pub enum AcquiredSettled<I> {
    Ready(Result<I, BoxError>),
    Pending(BoxFuture<Result<I, BoxError>>),
}

impl<I> Acquired<I, Direct> for I {
    const ASYNC: bool = false;
    fn acquired(self) -> AcquiredSettled<I> {
        AcquiredSettled::Ready(Ok(self))
    }
}

impl<I, E: Into<BoxError>> Acquired<I, Fallible<Direct>> for Result<I, E> {
    const ASYNC: bool = false;
    fn acquired(self) -> AcquiredSettled<I> {
        AcquiredSettled::Ready(self.map_err(Into::into))
    }
}

impl<I: Send + 'static, Fut, M> Acquired<I, Awaited<M>> for Fut
where
    Fut: Future + Send + 'static,
    Fut::Output: Acquired<I, M>,
{
    const ASYNC: bool = true;
    fn acquired(self) -> AcquiredSettled<I> {
        AcquiredSettled::Pending(Box::pin(async move {
            match self.await.acquired() {
                AcquiredSettled::Ready(value) => value,
                AcquiredSettled::Pending(inner) => inner.await,
            }
        }))
    }
}

/// The release function of [`Make::from_resource`](crate::Make::from_resource): it receives what
/// was acquired, as `&I` or as `Arc<I>`, and returns nothing, a `Result`, or (taking `Arc<I>`)
/// a future of either.
///
/// It is implemented by the library; the parameter `M` only tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a release function for `{I}`",
    note = "a release function is `Fn(&{I})` or `Fn(Arc<{I}>)`, returning `()` or a `Result<(), E>`; an asynchronous one is `Fn(Arc<{I}>)` returning a future of these"
)]
pub trait ReleaseFn<I, M>: Send + Sync + 'static {
    #[doc(hidden)]
    const ASYNC: bool;
    #[doc(hidden)]
    fn bind(this: Arc<Self>, value: Arc<I>) -> ReleaseHandle;
}

/// A release that is ready to run.
#[doc(hidden)]
pub struct ReleaseHandle(pub(crate) Release);

impl<I, F, R> ReleaseFn<I, ByRef> for F
where
    I: Send + Sync + 'static,
    F: Fn(&I) -> R + Send + Sync + 'static,
    R: ReleaseResult,
{
    const ASYNC: bool = false;
    fn bind(this: Arc<F>, value: Arc<I>) -> ReleaseHandle {
        ReleaseHandle(Release::Sync(Box::new(move || this(&value).into_result())))
    }
}

impl<I, F, R> ReleaseFn<I, Blocking<ByArc>> for F
where
    I: Send + Sync + 'static,
    F: Fn(Arc<I>) -> R + Send + Sync + 'static,
    R: ReleaseResult,
{
    const ASYNC: bool = false;
    fn bind(this: Arc<F>, value: Arc<I>) -> ReleaseHandle {
        ReleaseHandle(Release::Sync(Box::new(move || this(value).into_result())))
    }
}

impl<I, F, Fut, R> ReleaseFn<I, Awaiting<ByArc>> for F
where
    I: Send + Sync + 'static,
    F: Fn(Arc<I>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: ReleaseResult,
{
    const ASYNC: bool = true;
    fn bind(this: Arc<F>, value: Arc<I>) -> ReleaseHandle {
        ReleaseHandle(Release::Async(Box::new(move || {
            Box::pin(async move { this(value).await.into_result() })
        })))
    }
}

/// A type that the library can construct by itself: a struct whose fields are its dependencies.
///
/// Derive it, and the type is bound without naming a constructor:
///
/// ```
/// use std::sync::Arc;
/// use drist::{make, module, Component};
///
/// #[derive(Clone)]
/// struct Config { url: String }
///
/// #[derive(Component)]
/// struct Service {
///     config: Arc<Config>,          // a shared handle to the component Config
///     #[id("greeting")]
///     greeting: String,             // a clone of the component String named "greeting"
/// }
///
/// let app = module![
///     make::<Config>().from_value(Config { url: "db".to_string() }),
///     make::<String>().named("greeting").from_value("hello".to_string()),
///     make::<Service>(),
/// ];
/// # let _ = app;
/// ```
///
/// A field of type `Arc<T>` receives the component of `T`; a field of any other type `T`
/// receives a clone of the component of `T`. So a field of type `&'static T` receives a copy of
/// the component of type `&'static T`; a field that borrows with any other lifetime is refused.
/// `#[id("name")]` asks for a named component, and `#[default]` fills a field with
/// `Default::default()` instead of a component.
///
/// The derive sees how the type of a field is written, not what it resolves to. A type written
/// as a path whose last segment is `Arc` with one type argument, such as `Arc<T>` or
/// `std::sync::Arc<T>`, is taken for `Arc<T>`. An alias of `Arc` under another name is taken
/// for an ordinary type: its field receives a clone of the component of type `Arc<T>`.
pub trait Component: Sized + Send + Sync + 'static {
    /// The functoid that makes the value from its dependencies.
    fn constructor() -> Functoid<Self>;
}

/// The type of a key that is not `Sized`, for places that need a `Sized` marker.
///
/// What it couples with the type is data without that type, which assumes the exact type: a
/// definition of `fn(&())` is not one of `fn(&'static ())`. So the marker is invariant in `K`,
/// and the compiler refuses to take the one for the other:
///
/// ```compile_fail
/// let general: drist::Make<fn(&'static ())> = drist::make::<fn(&())>();
/// ```
///
/// while the same definition under its own type is accepted:
///
/// ```
/// let general: drist::Make<fn(&())> = drist::make::<fn(&())>();
/// # let _ = general;
/// ```
pub(crate) struct KeyMarker<K: ?Sized>(PhantomData<fn(*const K) -> *const K>);

impl<K: ?Sized> KeyMarker<K> {
    pub(crate) fn new() -> KeyMarker<K> {
        KeyMarker(PhantomData)
    }
}

impl<K: ?Sized> Clone for KeyMarker<K> {
    fn clone(&self) -> KeyMarker<K> {
        *self
    }
}

impl<K: ?Sized> Copy for KeyMarker<K> {}
