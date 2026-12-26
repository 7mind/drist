//! Functoids: functions together with the list of what they need.

use std::any::TypeId;
use std::fmt;
use std::sync::Arc;

use crate::component::markers::IsFunctoid;
use crate::component::{Erased, unerase};
use crate::key::{DIKey, short_function_name, short_type_name};

/// The components resolved for one call, in the order of the parameters that asked for them.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Args<'a> {
    values: &'a [Erased],
}

impl<'a> Args<'a> {
    pub(crate) fn new(values: &'a [Erased]) -> Args<'a> {
        Args { values }
    }

    fn component<K: ?Sized + Send + Sync + 'static>(self, index: usize) -> &'a Arc<K> {
        unerase::<K>(self.erased(index))
    }

    /// The components, to keep.
    pub(crate) fn to_vec(self) -> Vec<Erased> {
        self.values.to_vec()
    }

    /// The component of the parameter at `index`, without its type.
    pub(crate) fn erased(self, index: usize) -> &'a Erased {
        &self.values[index]
    }

    pub(crate) fn range(self, from: usize, to: usize) -> Args<'a> {
        Args {
            values: &self.values[from..to],
        }
    }
}

/// A type whose component can be borrowed as a parameter: `&T`.
///
/// Every `Sized` component type is, and so are `str` and slices. A trait object is when its
/// trait is marked with [`#[drist::interface]`](macro@crate::interface); the mark is needed
/// because `&dyn Trait` in a signature means a trait object that lives as long as the borrow,
/// which is another type than the `dyn Trait` of the key.
///
/// It is implemented by the library and by the macro, and is not meant to be implemented by
/// hand: `Key` must be the type the borrow is taken from, the type of the key, or the library
/// panics when it looks the component up.
#[diagnostic::on_unimplemented(
    message = "a component of type `{Self}` cannot be borrowed as a parameter",
    note = "mark the trait with #[drist::interface], or take `Arc<{Self}>`"
)]
pub trait Borrowable {
    /// The type of the key.
    type Key: ?Sized + Send + Sync + 'static;
    /// The type as a parameter sees it for the time of a call.
    #[doc(hidden)]
    type At<'a>: ?Sized + 'a;
    #[doc(hidden)]
    fn shorten<'a>(component: &'a Self::Key) -> &'a Self::At<'a>;
}

impl<T: Send + Sync + 'static> Borrowable for T {
    type Key = T;
    type At<'a> = T;
    fn shorten(component: &T) -> &T {
        component
    }
}

impl Borrowable for str {
    type Key = str;
    type At<'a> = str;
    fn shorten(component: &str) -> &str {
        component
    }
}

impl<T: Send + Sync + 'static> Borrowable for [T] {
    type Key = [T];
    type At<'a> = [T];
    fn shorten(component: &[T]) -> &[T] {
        component
    }
}

/// How a parameter receives the component of its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Access {
    /// `&T`: the component, borrowed for the time of the call.
    Borrowed,
    /// `Arc<T>`: a shared handle to the component.
    Shared,
    /// The component is made first and is not passed: see [`Functoid::add_dependency`].
    OrderOnly,
}

/// A parameter of a constructor: `&T` borrows the component of the key `T` for the time of the
/// call, `Arc<T>` receives a shared handle to it.
///
/// Nothing is passed by value: a component is shared by everything that depends on it. A
/// constructor that wants a copy takes `&T` and clones.
///
/// It is implemented by the library and is not meant to be implemented by hand: an
/// implementation must take its value from the component of `Key`, or the library panics.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a parameter of a constructor",
    note = "a parameter is `&T` or `Arc<T>`: a borrow of the component of type `T`, or a shared handle to it",
    note = "nothing is passed by value, because a component is shared: to own a copy, take `&T` and clone it"
)]
pub trait Param {
    /// The type of the key the parameter depends on.
    type Key: ?Sized + Send + Sync + 'static;
    #[doc(hidden)]
    type Item<'a>;
    #[doc(hidden)]
    const ACCESS: Access;
    #[doc(hidden)]
    fn extract<'a>(args: Args<'a>, index: usize) -> Self::Item<'a>;
}

impl<'x, T: ?Sized + Borrowable + 'x> Param for &'x T {
    type Key = T::Key;
    type Item<'a> = &'a T::At<'a>;
    const ACCESS: Access = Access::Borrowed;
    fn extract<'a>(args: Args<'a>, index: usize) -> &'a T::At<'a> {
        T::shorten(args.component::<T::Key>(index))
    }
}

impl<T: ?Sized + Send + Sync + 'static> Param for Arc<T> {
    type Key = T;
    type Item<'a> = Arc<T>;
    const ACCESS: Access = Access::Shared;
    fn extract<'a>(args: Args<'a>, index: usize) -> Arc<T> {
        Arc::clone(args.component::<T>(index))
    }
}

/// One parameter of a functoid: the key it depends on and how it receives the component.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParamInfo {
    pub(crate) key: DIKey,
    pub(crate) access: Access,
}

impl ParamInfo {
    pub(crate) fn of<P: Param>() -> ParamInfo {
        ParamInfo {
            key: DIKey::of::<P::Key>(),
            access: P::ACCESS,
        }
    }

    /// The key the parameter depends on.
    pub fn key(&self) -> &DIKey {
        &self.key
    }

    /// How the parameter receives the component.
    pub fn access(&self) -> Access {
        self.access
    }
}

impl fmt::Display for ParamInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.access {
            Access::Borrowed => write!(f, "&{}", self.key),
            Access::Shared => write!(f, "{}", self.key),
            Access::OrderOnly => write!(f, "+{}", self.key),
        }
    }
}

/// What makes two functoids the same computation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Identity {
    /// No state: the structure of the computation, written out flat. A function alone is one
    /// part. A composition is a part that says how many parts were composed, followed by the
    /// structures of those parts in the order of the composition: two computations have the
    /// same structure exactly when these sequences are equal. The sequence is flat so that an
    /// identity is compared, cloned and dropped without recursion, however deep the composition.
    Stateless(Arc<[Part]>),
    /// State: the address of the allocation that holds it, which nothing else has while the
    /// functoid lives.
    Instance(usize),
}

/// One element of the structure of a computation without state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// A function: its type. Every function and every closure has a type of its own.
    Function(TypeId),
    /// A composition of the given number of parts, whose structures follow.
    Composed(Composition, usize),
}

/// How a functoid was composed from others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Composition {
    /// [`Functoid::map`]: the functoid, then the function.
    Map,
    /// [`Functoid::map2`]: the two functoids, then the function that combines them.
    Map2,
    /// [`Make::from_resource`](crate::Make::from_resource): the acquiring function, then the
    /// release function.
    Resource,
    /// [`Make::from_factory`](crate::Make::from_factory): the function behind the factory.
    Factory,
}

impl Identity {
    pub(crate) fn of_type<F: 'static>() -> Identity {
        Identity::Stateless(Arc::from([Part::Function(TypeId::of::<F>())]))
    }

    pub(crate) fn of_allocation<T: ?Sized>(allocation: &Arc<T>) -> Identity {
        Identity::Instance(Arc::as_ptr(allocation) as *const () as usize)
    }

    /// The identity of a function held in `allocation`: its type when it has no state.
    pub(crate) fn of_function<F: 'static, T: ?Sized>(allocation: &Arc<T>) -> Identity {
        if std::mem::size_of::<F>() == 0 {
            Identity::of_type::<F>()
        } else {
            Identity::of_allocation(allocation)
        }
    }

    /// The identity of a composition held in `allocation`: its structure when no part has
    /// state.
    pub(crate) fn composed<T: ?Sized>(
        composition: Composition,
        parts: Vec<Identity>,
        allocation: &Arc<T>,
    ) -> Identity {
        let mut structure = vec![Part::Composed(composition, parts.len())];
        for part in &parts {
            match part {
                Identity::Stateless(inner) => structure.extend_from_slice(inner),
                Identity::Instance(_) => return Identity::of_allocation(allocation),
            }
        }
        Identity::Stateless(structure.into())
    }
}

pub(crate) type Call<R> = Arc<dyn for<'a> Fn(Args<'a>) -> R + Send + Sync>;

/// A computation of an `R` together with the list of components it needs.
///
/// The planner reads what a functoid needs and never runs it, so everything a constructor needs
/// is known before anything is constructed. A functoid has no way to ask for a component while
/// it runs, and there is no `flat_map`: what a computation needs must not depend on a value
/// that exists only when it runs.
///
/// A functoid is made from a function or a closure whose parameters are `&T` or `Arc<T>`
/// ([`Param`]), and definitions accept such functions directly, so a `Functoid` is named only
/// where one is composed:
///
/// ```
/// use std::sync::Arc;
/// use drist::Functoid;
///
/// struct Banner { text: String }
///
/// let length = Functoid::of(|banner: &Banner| banner.text.len());
/// let title = Functoid::<Arc<String>>::identity().annotate_arg(0, "title");
/// let summary = length.map2(title, |n, title| format!("{n} characters for the {title}"));
///
/// // summary depends on Banner and on the String named "title"
/// assert_eq!(summary.dependencies().len(), 2);
/// ```
pub struct Functoid<R> {
    pub(crate) params: Vec<ParamInfo>,
    /// How many of the parameters, from the first, the function receives; the others are
    /// dependencies that are only made before it runs.
    pub(crate) passed: usize,
    pub(crate) name: Arc<str>,
    pub(crate) identity: Identity,
    pub(crate) defects: Vec<String>,
    pub(crate) call: Call<R>,
}

impl<R> Clone for Functoid<R> {
    fn clone(&self) -> Functoid<R> {
        Functoid {
            params: self.params.clone(),
            passed: self.passed,
            name: Arc::clone(&self.name),
            identity: self.identity.clone(),
            defects: self.defects.clone(),
            call: Arc::clone(&self.call),
        }
    }
}

impl<R: 'static> Functoid<R> {
    /// The functoid of a function or a closure.
    pub fn of<F, P>(function: F) -> Functoid<R>
    where
        F: IntoFunctoid<R, P>,
    {
        function.into_functoid()
    }

    /// The functoid that needs nothing and produces clones of a value.
    pub fn pure(value: R) -> Functoid<R>
    where
        R: Clone + Send + Sync,
    {
        let value = Arc::new(value);
        let identity = Identity::of_allocation(&value);
        Functoid {
            params: Vec::new(),
            passed: 0,
            name: Arc::from("value"),
            identity,
            defects: Vec::new(),
            call: Arc::new(move |_| R::clone(&value)),
        }
    }

    /// The parameters, in order.
    pub fn params(&self) -> &[ParamInfo] {
        &self.params
    }

    /// The keys the functoid needs, each once, in the order of their first occurrence.
    pub fn dependencies(&self) -> Vec<DIKey> {
        unique_keys(self.params.iter().map(|p| p.key.clone()))
    }

    /// The mistakes that were made while the functoid was composed, such as a parameter
    /// position it does not have. A module that holds the functoid reports them.
    pub fn defects(&self) -> &[String] {
        &self.defects
    }

    /// What the functoid is made of, for plans and messages: the name of the function.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Transforms the value the functoid produces. What it needs stays the same.
    pub fn map<B: 'static, G>(self, g: G) -> Functoid<B>
    where
        G: Fn(R) -> B + Send + Sync + 'static,
    {
        let Functoid {
            params,
            passed,
            name,
            identity,
            defects,
            call,
        } = self;
        let call: Call<B> = Arc::new(move |args| g(call(args)));
        let identity = Identity::composed(
            Composition::Map,
            vec![identity, Identity::of_function::<G, _>(&call)],
            &call,
        );
        Functoid {
            params,
            passed,
            name,
            identity,
            defects,
            call,
        }
    }

    /// Combines the values of two functoids. The result needs what both need.
    pub fn map2<B: 'static, C: 'static, G>(self, other: Functoid<B>, g: G) -> Functoid<C>
    where
        G: Fn(R, B) -> C + Send + Sync + 'static,
    {
        let first = self.params.len();
        let total = first + other.params.len();
        let (left, right) = (self.call, other.call);
        let (left_passed, right_passed) = (self.passed, other.passed);
        let call: Call<C> = Arc::new(move |args| {
            g(
                left(args.range(0, left_passed)),
                right(args.range(first, first + right_passed)),
            )
        });
        let identity = Identity::composed(
            Composition::Map2,
            vec![
                self.identity,
                other.identity,
                Identity::of_function::<G, _>(&call),
            ],
            &call,
        );
        let mut params = self.params;
        params.extend(other.params);
        let mut defects = self.defects;
        defects.extend(other.defects);
        Functoid {
            params,
            passed: total,
            name: Arc::from(format!("{}+{}", self.name, other.name)),
            identity,
            defects,
            call,
        }
    }

    /// Pairs the values of two functoids.
    pub fn zip<B: 'static>(self, other: Functoid<B>) -> Functoid<(R, B)> {
        self.map2(other, |a, b| (a, b))
    }

    /// Declares a further dependency: the component of `T` is made before the functoid runs and
    /// is not passed to it. A key that the functoid depends on already adds nothing.
    pub fn add_dependency<T: ?Sized + Send + Sync + 'static>(self) -> Functoid<R> {
        self.add_dependency_key(DIKey::of::<T>())
    }

    /// Declares a further dependency on a named component; see [`Functoid::add_dependency`].
    pub fn add_dependency_named<T: ?Sized + Send + Sync + 'static>(
        self,
        name: impl Into<Arc<str>>,
    ) -> Functoid<R> {
        self.add_dependency_key(DIKey::named::<T>(name))
    }

    /// Declares a further dependency on the component of a key; see
    /// [`Functoid::add_dependency`]. A key that the functoid depends on already adds nothing.
    pub fn add_dependency_key(mut self, key: DIKey) -> Functoid<R> {
        add_dependency(&mut self.params, key);
        self
    }

    /// Makes the parameter at a position depend on a named component. Positions are those of
    /// [`Functoid::params`], from zero.
    ///
    /// A position that the functoid does not have is a mistake of the definition: it is kept
    /// and reported when the module that holds the functoid is validated, planned or verified.
    pub fn annotate_arg(mut self, index: usize, name: impl Into<Arc<str>>) -> Functoid<R> {
        if let Err(defect) = annotate_arg(&self.name, &mut self.params, index, name.into()) {
            self.defects.push(defect);
        }
        self
    }

    /// Makes the only unnamed parameter of the type `T` depend on a named component.
    ///
    /// A type that no unnamed parameter has, or that several have, is a mistake of the
    /// definition, reported like that of [`Functoid::annotate_arg`]: repeated types are common
    /// in constructors, and naming all of them would be a guess.
    pub fn annotate_type<T: ?Sized + 'static>(mut self, name: impl Into<Arc<str>>) -> Functoid<R> {
        if let Err(defect) =
            annotate_type(&self.name, &mut self.params, DIKey::of::<T>(), name.into())
        {
            self.defects.push(defect);
        }
        self
    }
}

impl<T: ?Sized + Send + Sync + 'static> Functoid<Arc<T>> {
    /// The functoid that produces the component of the unnamed key of `T` itself.
    pub fn identity() -> Functoid<Arc<T>> {
        Functoid::of(|component: Arc<T>| component).renamed("identity")
    }
}

impl<R> Functoid<R> {
    pub(crate) fn renamed(mut self, name: &str) -> Functoid<R> {
        self.name = Arc::from(name);
        self
    }

    /// The functoid as a text: `name(parameters)`.
    pub(crate) fn signature(&self) -> String {
        signature(&self.name, &self.params)
    }
}

impl<R> fmt::Display for Functoid<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.signature())
    }
}

impl<R> fmt::Debug for Functoid<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Functoid({})", self.signature())
    }
}

/// The functoid of a derived [`Component`](crate::Component): `function` makes the value from
/// its dependencies, and `names` lists the positions of the parameters that depend on named
/// components.
#[doc(hidden)]
pub fn component_functoid<T: 'static, F, P>(
    function: F,
    names: &[(usize, &'static str)],
) -> Functoid<T>
where
    F: IntoFunctoid<T, P>,
{
    let mut functoid = function
        .into_functoid()
        .renamed(&short_type_name(std::any::type_name::<T>()));
    for (index, name) in names {
        functoid = functoid.annotate_arg(*index, *name);
    }
    functoid
}

/// Naming a parameter with nothing is more likely a mistake than a wish for the unnamed key.
const EMPTY_NAME: &str = "the name of a dependency must not be empty";

pub(crate) fn annotate_arg(
    function: &str,
    params: &mut [ParamInfo],
    index: usize,
    name: Arc<str>,
) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("annotate_arg: {EMPTY_NAME}"));
    }
    let count = params.len();
    match params.get_mut(index) {
        Some(param) if param.access != Access::OrderOnly => {
            param.key = param.key.clone().with_name(name);
            Ok(())
        }
        Some(param) => Err(format!(
            "annotate_arg: the parameter {index} of {function} is the added dependency {}, which is named where it is added",
            param.key
        )),
        None => Err(format!(
            "annotate_arg: {function} has {count} parameters, so there is no parameter {index}"
        )),
    }
}

pub(crate) fn annotate_type(
    function: &str,
    params: &mut [ParamInfo],
    wanted: DIKey,
    name: Arc<str>,
) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("annotate_type: {EMPTY_NAME}"));
    }
    let matching: Vec<usize> = params
        .iter()
        .enumerate()
        .filter(|(_, p)| p.access != Access::OrderOnly && p.key == wanted)
        .map(|(i, _)| i)
        .collect();
    match matching.as_slice() {
        [index] => {
            params[*index].key = wanted.with_name(name);
            Ok(())
        }
        [] => Err(format!(
            "annotate_type: {function} has no unnamed parameter of type {wanted}"
        )),
        many => Err(format!(
            "annotate_type: {function} has {} unnamed parameters of type {wanted}; name them by position with annotate_arg",
            many.len()
        )),
    }
}

/// Adds a dependency that is made first and not passed, unless it was added before. The
/// parameters that the function takes are not looked at: the key of one can still change, by an
/// annotation or because it is the component that a modification modifies.
pub(crate) fn add_dependency(params: &mut Vec<ParamInfo>, key: DIKey) {
    let added = |param: &ParamInfo| param.access == Access::OrderOnly && param.key == key;
    if !params.iter().any(added) {
        params.push(ParamInfo {
            key,
            access: Access::OrderOnly,
        });
    }
}

pub(crate) fn signature(name: &str, params: &[ParamInfo]) -> String {
    let params: Vec<String> = params.iter().map(ParamInfo::to_string).collect();
    format!("{name}({})", params.join(", "))
}

pub(crate) fn unique_keys(keys: impl IntoIterator<Item = DIKey>) -> Vec<DIKey> {
    let mut out: Vec<DIKey> = Vec::new();
    for key in keys {
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// A function that can be called once with components: what [`Injector::run`](crate::Injector::run)
/// and a run of a subcontext take.
///
/// It is implemented for functions and closures of up to 16 parameters, each `&T` or `Arc<T>`,
/// and for a [`Functoid`]. The parameter `P` only tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be called with components",
    note = "a function or closure of up to 16 parameters is expected, each `&T` or `Arc<T>`; annotate the parameter types of a closure",
    note = "a `&dyn Trait` parameter needs its trait to be marked with #[drist::interface]",
    note = "a trait object behind a type alias (`type Alias = dyn Trait;`) cannot be borrowed as `&Alias`: write `&dyn Trait`, or take `Arc<Alias>`"
)]
pub trait Inject<R, P>: Sized {
    #[doc(hidden)]
    fn params(&self) -> Vec<ParamInfo>;
    #[doc(hidden)]
    fn defects(&self) -> Vec<String>;
    #[doc(hidden)]
    fn call(self, args: Args<'_>) -> R;
}

/// A function that can serve as a constructor: a function or a closure of up to 16 parameters,
/// each `&T` or `Arc<T>` ([`Param`]), or a [`Functoid`].
///
/// The function is kept in a module and may be called once per locator, from any thread, so it
/// is `Fn + Send + Sync + 'static`. An asynchronous constructor is a function that returns a
/// future. The future is `'static`, so it must not keep a borrow of a parameter: an `async fn`
/// or an `async` block that uses a parameter takes it as `Arc<T>`, while a function that reads
/// a `&T` parameter and returns a future that does not borrow from it is accepted.
///
/// The parameter `P` only tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a constructor",
    note = "a constructor is a function or a closure of up to 16 parameters, each `&T` or `Arc<T>`, that is `Send + Sync + 'static`; annotate the parameter types of a closure",
    note = "a `&dyn Trait` parameter needs its trait to be marked with #[drist::interface]; the future of an asynchronous constructor must not keep a borrow of a parameter: an `async fn` or block that uses one takes `Arc<T>`",
    note = "a trait object behind a type alias (`type Alias = dyn Trait;`) cannot be borrowed as `&Alias`: write `&dyn Trait`, or take `Arc<Alias>`"
)]
pub trait IntoFunctoid<R, P>: Sized {
    /// The functoid of the function.
    fn into_functoid(self) -> Functoid<R>;
}

impl<R> IntoFunctoid<R, IsFunctoid> for Functoid<R> {
    fn into_functoid(self) -> Functoid<R> {
        self
    }
}

impl<R> Inject<R, IsFunctoid> for Functoid<R> {
    fn params(&self) -> Vec<ParamInfo> {
        self.params.clone()
    }
    fn defects(&self) -> Vec<String> {
        self.defects.clone()
    }
    fn call(self, args: Args<'_>) -> R {
        (self.call)(args.range(0, self.passed))
    }
}

/// Says that the first parameter of a function receives the component of the key `K`: what a
/// modification and a release function must do.
#[diagnostic::on_unimplemented(
    message = "the first parameter of the function must receive the component `{K}`",
    note = "its first parameter is `&{K}` or `Arc<{K}>`"
)]
pub trait FirstParam<K: ?Sized> {}

// a functoid is checked when the definition is built
impl<K: ?Sized> FirstParam<K> for IsFunctoid {}

macro_rules! arity {
    ($($p:ident $i:tt),*) => {
        impl<F, R, $($p: Param),*> Inject<R, fn($($p,)*)> for F
        where
            F: FnOnce($($p),*) -> R,
            F: for<'a> FnOnce($($p::Item<'a>),*) -> R,
        {
            fn params(&self) -> Vec<ParamInfo> {
                vec![$(ParamInfo::of::<$p>()),*]
            }
            fn defects(&self) -> Vec<String> {
                Vec::new()
            }
            #[allow(unused_variables)]
            fn call(self, args: Args<'_>) -> R {
                (self)($($p::extract(args, $i)),*)
            }
        }

        impl<F, R, $($p: Param),*> IntoFunctoid<R, fn($($p,)*)> for F
        where
            F: Send + Sync + 'static,
            F: Fn($($p),*) -> R,
            F: for<'a> Fn($($p::Item<'a>),*) -> R,
            R: 'static,
        {
            fn into_functoid(self) -> Functoid<R> {
                #[allow(unused_variables)]
                let call: Call<R> = Arc::new(move |args| (self)($($p::extract(args, $i)),*));
                let params = vec![$(ParamInfo::of::<$p>()),*];
                Functoid {
                    passed: params.len(),
                    params,
                    name: Arc::from(short_function_name(std::any::type_name::<F>())),
                    identity: Identity::of_function::<F, _>(&call),
                    defects: Vec::new(),
                    call,
                }
            }
        }
    };
}

macro_rules! first_param {
    ($first:ident $(, $rest:ident)*) => {
        impl<K: ?Sized + Send + Sync + 'static, $first: Param<Key = K>, $($rest),*> FirstParam<K> for fn($first, $($rest,)*) {}
    };
}

arity!();
arity!(P0 0);
arity!(P0 0, P1 1);
arity!(P0 0, P1 1, P2 2);
arity!(P0 0, P1 1, P2 2, P3 3);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10, P11 11);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10, P11 11, P12 12);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10, P11 11, P12 12, P13 13);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10, P11 11, P12 12, P13 13, P14 14);
arity!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7, P8 8, P9 9, P10 10, P11 11, P12 12, P13 13, P14 14, P15 15);

first_param!(P0);
first_param!(P0, P1);
first_param!(P0, P1, P2);
first_param!(P0, P1, P2, P3);
first_param!(P0, P1, P2, P3, P4);
first_param!(P0, P1, P2, P3, P4, P5);
first_param!(P0, P1, P2, P3, P4, P5, P6);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12);
first_param!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13);
first_param!(
    P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13, P14
);
first_param!(
    P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13, P14, P15
);
