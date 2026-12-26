//! The definitions a module is made of: `make`, `many`, `modify` and `make_subcontext`.

use std::any::Any;
use std::sync::Arc;

use crate::axis::{Choice, IntoChoices, conjunction_defects, unique_choices};
use crate::binding::{
    Annotation, Binding, BindingData, BindingKind, MadeErased, Origin, Produced, Provider,
    ProviderCall, SetAssembler,
};
use crate::component::{
    Acquired, AcquiredSettled, Component, IntoShared, KeyMarker, Outcome, ReleaseFn, ReleaseHandle,
    erase,
};
use crate::factory::FactoryFn;
use crate::functoid::{
    Access, Composition, FirstParam, Functoid, Identity, IntoFunctoid, Param, ParamInfo,
};
use crate::key::DIKey;
use crate::module::Module;
use crate::set::Set;
use crate::subcontext::{Subcontext, SubcontextDef};

/// Something a module is made of: a definition built with [`make`], [`many`], [`modify`] or
/// [`make_subcontext`], another [`Module`], or a collection of these.
pub trait IntoBindings {
    /// The bindings, in the order of their definition.
    fn into_bindings(self) -> Vec<Binding>;
}

impl IntoBindings for Binding {
    fn into_bindings(self) -> Vec<Binding> {
        vec![self]
    }
}

impl<D: IntoBindings> IntoBindings for Vec<D> {
    fn into_bindings(self) -> Vec<Binding> {
        self.into_iter()
            .flat_map(IntoBindings::into_bindings)
            .collect()
    }
}

impl<D: IntoBindings> IntoBindings for Option<D> {
    fn into_bindings(self) -> Vec<Binding> {
        self.map_or_else(Vec::new, IntoBindings::into_bindings)
    }
}

/// A definition under construction. Every step of the DSL changes a draft; sealing it builds the
/// binding.
#[derive(Clone)]
struct Draft {
    key: DIKey,
    kind: BindingKind,
    tags: Vec<Choice>,
    annotations: Vec<Annotation>,
    origin: Origin,
    provider: Option<Provider>,
    defects: Vec<String>,
    sub: Option<SubcontextDef>,
    assemble: Option<SetAssembler>,
}

impl Draft {
    fn new(key: DIKey, kind: BindingKind, origin: Origin) -> Draft {
        Draft {
            key,
            kind,
            tags: Vec::new(),
            annotations: Vec::new(),
            origin,
            provider: None,
            defects: Vec::new(),
            sub: None,
            assemble: None,
        }
    }

    fn name(&mut self, name: Arc<str>) {
        self.key = self.key.clone().with_name(name);
    }

    fn seal(self) -> Binding {
        let mut defects = self.defects;
        defects.extend(conjunction_defects(&self.tags));
        Binding(Arc::new(BindingData {
            key: self.key,
            kind: self.kind,
            tags: unique_choices(&self.tags),
            provider: self.provider,
            origin: self.origin,
            annotations: self.annotations,
            defects,
            sub: self.sub,
            assemble: self.assemble,
        }))
    }

    /// Applies a change to the parameters of the provider; a draft without one is faulty
    /// already, and its first mistake is the one to report.
    fn change_params(
        &mut self,
        change: impl FnOnce(&str, &mut Vec<ParamInfo>) -> Result<(), String>,
    ) {
        if let Some(provider) = &mut self.provider {
            let name = Arc::clone(&provider.name);
            if let Err(defect) = change(&name, &mut provider.params) {
                self.defects.push(defect);
            }
        }
    }
}

/// The provider that hands out the component of another key as the component `K`.
fn reference<I, K, M>(target: DIKey, name: &str) -> Provider
where
    I: ?Sized + Send + Sync + 'static,
    K: ?Sized + Send + Sync + 'static,
    Arc<I>: IntoShared<K, M>,
{
    let call: ProviderCall = Arc::new(|args| {
        let component: Arc<I> = <Arc<I> as Param>::extract(args, 0);
        Produced::Ready(Ok(MadeErased {
            value: erase::<K>(component.into_shared()),
            release: None,
        }))
    });
    Provider {
        params: vec![ParamInfo {
            key: target,
            access: Access::Shared,
        }],
        passed: 1,
        name: Arc::from(name),
        is_async: false,
        identity: Identity::of_type::<(KeyMarker<I>, KeyMarker<K>)>(),
        call,
    }
}

// ---- make ----

/// A binding of the key of `K` that has no implementation yet; see [`make`].
#[must_use = "a definition does nothing until it is put into a module"]
pub struct Make<K: ?Sized> {
    draft: Draft,
    key: KeyMarker<K>,
}

impl<K: ?Sized> Clone for Make<K> {
    fn clone(&self) -> Make<K> {
        Make {
            draft: self.draft.clone(),
            key: self.key,
        }
    }
}

/// Starts the binding of the component of type `K`:
///
/// ```
/// # use std::sync::Arc;
/// # use drist::{make, module, Axis};
/// # #[drist::interface] trait Repository: Send + Sync {}
/// # struct Config; struct Postgres; struct Pool;
/// # impl Repository for Postgres {}
/// # impl Postgres { fn connect(_: &Config) -> Postgres { Postgres } }
/// # impl Pool { fn open(_: &Config) -> Pool { Pool } fn close(&self) {} }
/// # #[derive(Clone, Copy, Axis)] enum Repo { Prod, Dummy }
/// # let config = Config;
/// let definitions = module![
///     make::<Config>().from_value(config),
///     make::<dyn Repository>().tagged(Repo::Prod).from(Postgres::connect),
///     make::<String>().named("dsn").from(|| "postgres://localhost".to_string()),
///     make::<Pool>().from_resource(Pool::open, Pool::close),
/// ];
/// # let _ = definitions;
/// ```
///
/// `K` is the type other components ask for. When it is a trait object, the compiler checks
/// that what the constructor returns implements the trait ([`Outcome`]).
///
/// A definition is a value: every method returns a new definition, and a definition takes
/// effect when it is put into a [`Module`].
#[track_caller]
pub fn make<K: ?Sized + Send + Sync + 'static>() -> Make<K> {
    Make {
        draft: Draft::new(DIKey::of::<K>(), BindingKind::Make, Origin::caller()),
        key: KeyMarker::new(),
    }
}

impl<K: ?Sized + Send + Sync + 'static> Make<K> {
    /// Gives the key a name, which tells it apart from other components of the same type.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Make<K> {
        self.draft.name(name.into());
        self
    }

    /// Makes the binding conditional: it applies only when the activation has all the given
    /// choices. Repeated calls add to the condition.
    pub fn tagged(mut self, choices: impl IntoChoices) -> Make<K> {
        self.draft.tags.extend(choices.into_choices());
        self
    }

    /// Attaches a value to the definition. Planning ignores it; tools that read modules get it
    /// back from [`Binding::annotation`]. Aliases of the binding do not carry it.
    pub fn annotated<A: Any + PartialEq + Send + Sync>(mut self, value: A) -> Make<K> {
        self.draft.annotations.push(Annotation::new(value));
        self
    }

    fn bound(mut self, provider: Provider, defects: Vec<String>) -> Bound<K> {
        self.draft.defects.extend(defects);
        self.draft.provider = Some(provider);
        Bound {
            draft: self.draft,
            aliases: Vec::new(),
            key: self.key,
        }
    }

    /// Binds the key to a constructor: a function or a closure whose parameters are its
    /// dependencies ([`IntoFunctoid`]) and whose result can become the component
    /// ([`Outcome`]). A [`Functoid`] is accepted in place of the function.
    pub fn from<F, R, P, M>(self, constructor: F) -> Bound<K>
    where
        F: IntoFunctoid<R, P>,
        R: Outcome<K, M> + 'static,
    {
        let functoid = constructor.into_functoid();
        let defects = functoid.defects.clone();
        self.bound(Provider::of::<K, R, M>(functoid), defects)
    }

    /// Binds the key, a function type, to a factory: a function that makes a new value on
    /// every call. This is assisted injection: whoever calls the factory supplies its
    /// arguments, and everything else the function needs is a dependency of the factory, taken
    /// from the object graph once, when the factory is made.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use drist::{make, module, Injector};
    ///
    /// struct Greeter { greeting: String }
    /// struct Letter { text: String }
    ///
    /// impl Letter {
    ///     fn new(greeter: &Greeter, recipient: String) -> Letter {
    ///         Letter { text: format!("{}, {recipient}!", greeter.greeting) }
    ///     }
    /// }
    ///
    /// type LetterWriter = dyn Fn(String) -> Letter + Send + Sync;
    ///
    /// let app = module![
    ///     make::<Greeter>().from(|| Greeter { greeting: "Hello".to_string() }),
    ///     make::<LetterWriter>().from_factory(Letter::new),
    /// ];
    ///
    /// let text = Injector::new().run(&app, (), |write: Arc<LetterWriter>| write("Ada".to_string()).text)?;
    /// assert_eq!(text, "Hello, Ada!");
    /// # Ok::<(), drist::Error>(())
    /// ```
    ///
    /// The function takes its dependencies first and the arguments of the factory last
    /// ([`FactoryFn`]). What a factory makes belongs to its caller: the locator neither shares
    /// nor releases it. A factory whose arguments are borrowed, or that needs more than the
    /// function type can say, is an ordinary constructor that returns a closure.
    pub fn from_factory<F, P>(self, constructor: F) -> Bound<K>
    where
        F: FactoryFn<K, P>,
    {
        self.from(constructor.into_factory())
    }

    /// Binds the key to a value that exists already. Every locator receives the same value.
    pub fn from_value<V, M>(self, value: V) -> Bound<K>
    where
        V: IntoShared<K, M>,
    {
        self.bound(Provider::value::<K>(value.into_shared()), Vec::new())
    }

    /// Binds the key to the type `I`, made by its [`Component`] implementation.
    pub fn from_type<I, M>(self) -> Bound<K>
    where
        I: Component + IntoShared<K, M>,
    {
        self.from(I::constructor())
    }

    /// Binds the key to a resource: `acquire` is a constructor like that of [`Make::from`], and
    /// `release` receives what it acquired when the locator is closed.
    ///
    /// ```
    /// # use drist::{make, module};
    /// struct Pool;
    /// impl Pool {
    ///     fn open() -> Result<Pool, std::io::Error> { Ok(Pool) }
    ///     fn close(&self) {}
    /// }
    ///
    /// let definitions = module![make::<Pool>().from_resource(Pool::open, Pool::close)];
    /// # let _ = definitions;
    /// ```
    ///
    /// `acquire` returns the value, a `Result` of it or a future of either ([`Acquired`]);
    /// `release` takes `&I` or `Arc<I>` ([`ReleaseFn`]). A resource whose release is not a
    /// function of the value is a constructor that returns a [`Lifecycle`](crate::Lifecycle).
    pub fn from_resource<F, X, I, P, MA, MS, Rel, MR>(self, acquire: F, release: Rel) -> Bound<K>
    where
        F: IntoFunctoid<X, P>,
        X: Acquired<I, MA> + 'static,
        I: Send + Sync + 'static,
        Arc<I>: IntoShared<K, MS>,
        Rel: ReleaseFn<I, MR>,
    {
        let Functoid {
            params,
            passed,
            name,
            identity,
            defects,
            call,
        } = acquire.into_functoid();
        let release = Arc::new(release);
        let release_identity = Identity::of_function::<Rel, _>(&release);
        let call: ProviderCall = Arc::new(move |args| {
            let release = Arc::clone(&release);
            let finish = move |value: I| {
                let held = Arc::new(value);
                let component: Arc<K> = Arc::clone(&held).into_shared();
                let ReleaseHandle(release) = Rel::bind(release, held);
                MadeErased {
                    value: erase(component),
                    release: Some(release),
                }
            };
            match call(args).acquired() {
                AcquiredSettled::Ready(value) => Produced::Ready(value.map(finish)),
                AcquiredSettled::Pending(future) => {
                    Produced::Pending(Box::pin(async move { future.await.map(finish) }))
                }
            }
        });
        let identity = Identity::composed(
            Composition::Resource,
            vec![identity, release_identity],
            &call,
        );
        let provider = Provider {
            params,
            passed,
            name,
            is_async: X::ASYNC || Rel::ASYNC,
            identity,
            call,
        };
        self.bound(provider, defects)
    }

    /// Binds the key to the component of the unnamed key of `I`: it says which of the existing
    /// components serves as the `K`.
    pub fn using<I, M>(self) -> Bound<K>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<K, M>,
    {
        self.using_key::<I, M>(DIKey::of::<I>())
    }

    /// Binds the key to the component of the named key of `I`; see [`Make::using`].
    pub fn using_named<I, M>(self, name: impl Into<Arc<str>>) -> Bound<K>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<K, M>,
    {
        self.using_key::<I, M>(DIKey::named::<I>(name))
    }

    fn using_key<I, M>(self, target: DIKey) -> Bound<K>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<K, M>,
    {
        self.bound(reference::<I, K, M>(target, "ref"), Vec::new())
    }
}

impl<T: Component> IntoBindings for Make<T> {
    fn into_bindings(self) -> Vec<Binding> {
        self.from_type::<T, _>().into_bindings()
    }
}

/// How an alias refers to the binding it is an alias of, once the key of that binding is known.
type AliasProvider = Arc<dyn Fn(DIKey) -> Provider + Send + Sync>;

#[derive(Clone)]
struct Alias {
    key: DIKey,
    origin: Origin,
    provider: AliasProvider,
}

/// A binding of the key of `K` with its implementation; see [`make`].
#[must_use = "a definition does nothing until it is put into a module"]
pub struct Bound<K: ?Sized> {
    draft: Draft,
    aliases: Vec<Alias>,
    key: KeyMarker<K>,
}

impl<K: ?Sized> Clone for Bound<K> {
    fn clone(&self) -> Bound<K> {
        Bound {
            draft: self.draft.clone(),
            aliases: self.aliases.clone(),
            key: self.key,
        }
    }
}

impl<K: ?Sized + Send + Sync + 'static> Bound<K> {
    /// Gives the key a name, which tells it apart from other components of the same type.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Bound<K> {
        self.draft.name(name.into());
        self
    }

    /// Makes the binding, and its aliases, conditional: it applies only when the activation has
    /// all the given choices. Repeated calls add to the condition.
    pub fn tagged(mut self, choices: impl IntoChoices) -> Bound<K> {
        self.draft.tags.extend(choices.into_choices());
        self
    }

    /// Attaches a value to the definition; see [`Make::annotated`].
    pub fn annotated<A: Any + PartialEq + Send + Sync>(mut self, value: A) -> Bound<K> {
        self.draft.annotations.push(Annotation::new(value));
        self
    }

    /// Makes the parameter at a position depend on a named component; see
    /// [`Functoid::annotate_arg`].
    pub fn annotate_arg(mut self, index: usize, name: impl Into<Arc<str>>) -> Bound<K> {
        let name = name.into();
        self.draft.change_params(|function, params| {
            crate::functoid::annotate_arg(function, params, index, name)
        });
        self
    }

    /// Makes the only unnamed parameter of the type `T` depend on a named component; see
    /// [`Functoid::annotate_type`].
    pub fn annotate_type<T: ?Sized + 'static>(mut self, name: impl Into<Arc<str>>) -> Bound<K> {
        let name = name.into();
        self.draft.change_params(|function, params| {
            crate::functoid::annotate_type(function, params, DIKey::of::<T>(), name)
        });
        self
    }

    /// Declares a further dependency: the component of `T` is made before this one and is not
    /// passed to its constructor. A key that the binding depends on already adds nothing.
    pub fn add_dependency<T: ?Sized + Send + Sync + 'static>(self) -> Bound<K> {
        self.add_dependency_key(DIKey::of::<T>())
    }

    /// Declares a further dependency on a named component; see [`Bound::add_dependency`].
    pub fn add_dependency_named<T: ?Sized + Send + Sync + 'static>(
        self,
        name: impl Into<Arc<str>>,
    ) -> Bound<K> {
        self.add_dependency_key(DIKey::named::<T>(name))
    }

    /// Declares a further dependency on the component of a key; see [`Bound::add_dependency`].
    pub fn add_dependency_key(mut self, key: DIKey) -> Bound<K> {
        if let Some(provider) = &mut self.draft.provider {
            provider.add_dependency(key);
        }
        self
    }

    /// Makes the same component available under the unnamed key of `A` as well, under the same
    /// condition: the same object, not a copy.
    #[track_caller]
    pub fn aliased<A, M>(self) -> Bound<K>
    where
        A: ?Sized + Send + Sync + 'static,
        Arc<K>: IntoShared<A, M>,
    {
        self.alias::<A, M>(DIKey::of::<A>(), Origin::caller())
    }

    /// Makes the same component available under the named key of `A` as well; see
    /// [`Bound::aliased`].
    #[track_caller]
    pub fn aliased_named<A, M>(self, name: impl Into<Arc<str>>) -> Bound<K>
    where
        A: ?Sized + Send + Sync + 'static,
        Arc<K>: IntoShared<A, M>,
    {
        self.alias::<A, M>(DIKey::named::<A>(name), Origin::caller())
    }

    fn alias<A, M>(mut self, key: DIKey, origin: Origin) -> Bound<K>
    where
        A: ?Sized + Send + Sync + 'static,
        Arc<K>: IntoShared<A, M>,
    {
        self.aliases.push(Alias {
            key,
            origin,
            provider: Arc::new(|target| reference::<K, A, M>(target, "ref")),
        });
        self
    }
}

impl<K: ?Sized> IntoBindings for Bound<K> {
    fn into_bindings(self) -> Vec<Binding> {
        let mut out = Vec::with_capacity(1 + self.aliases.len());
        for alias in self.aliases {
            let mut draft = Draft::new(alias.key, BindingKind::Make, alias.origin);
            draft.tags = self.draft.tags.clone();
            if draft.key == self.draft.key {
                draft
                    .defects
                    .push("an alias must differ from the key it is an alias of".to_string());
            } else {
                draft.provider = Some((alias.provider)(self.draft.key.clone()));
            }
            out.push(draft.seal());
        }
        out.insert(0, self.draft.seal());
        out
    }
}

// ---- many ----

/// The binding of a set of `T`, the component [`Set<T>`]; see [`many`].
#[must_use = "a definition does nothing until it is put into a module"]
pub struct Many<T: ?Sized> {
    declaration: Draft,
    elements: Vec<Draft>,
    element: KeyMarker<T>,
}

impl<T: ?Sized> Clone for Many<T> {
    fn clone(&self) -> Many<T> {
        Many {
            declaration: self.declaration.clone(),
            elements: self.elements.clone(),
            element: self.element,
        }
    }
}

/// Declares a set: the component [`Set<T>`], assembled from elements that are bound one by one,
/// possibly in different modules.
///
/// ```
/// # use drist::{many, module, Axis};
/// # #[drist::interface] trait Plugin: Send + Sync {}
/// # struct Audit; struct Metrics; struct Health;
/// # impl Plugin for Audit {} impl Plugin for Metrics {} impl Plugin for Health {}
/// # #[derive(Clone, Copy, Axis)] enum Repo { Prod, Dummy }
/// let plugins = module![
///     many::<dyn Plugin>()
///         .add(|| Audit).tagged(Repo::Prod)
///         .add(|| Metrics),
///     drist::make::<Health>().from(|| Health),
///     many::<dyn Plugin>().add_ref::<Health, _>(),
/// ];
/// # let _ = plugins;
/// ```
///
/// Each element has its own condition; the set holds the elements whose condition the
/// activation satisfies, in the order of their definition. A set that is declared and has no
/// such element is empty.
#[track_caller]
pub fn many<T: ?Sized + Send + Sync + 'static>() -> Many<T> {
    let mut declaration = Draft::new(DIKey::of::<Set<T>>(), BindingKind::Set, Origin::caller());
    declaration.assemble = Some(Set::<T>::assemble);
    Many {
        declaration,
        elements: Vec::new(),
        element: KeyMarker::new(),
    }
}

impl<T: ?Sized + Send + Sync + 'static> Many<T> {
    /// Gives the key of the set a name.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Many<T> {
        let name = name.into();
        self.declaration.name(Arc::clone(&name));
        for element in &mut self.elements {
            element.name(Arc::clone(&name));
        }
        self
    }

    fn element(
        mut self,
        kind: BindingKind,
        provider: Provider,
        defects: Vec<String>,
        origin: Origin,
    ) -> Many<T> {
        let mut draft = Draft::new(self.declaration.key.clone(), kind, origin);
        // an element alone in a module still makes its set
        draft.assemble = self.declaration.assemble;
        draft.provider = Some(provider);
        draft.defects = defects;
        self.elements.push(draft);
        self
    }

    /// Adds an element made by a constructor or a functoid, as [`Make::from`] does for a single
    /// component.
    #[track_caller]
    #[allow(
        clippy::should_implement_trait,
        reason = "`add` is the word of the DSL for an element of a set"
    )]
    pub fn add<F, R, P, M>(self, constructor: F) -> Many<T>
    where
        F: IntoFunctoid<R, P>,
        R: Outcome<T, M> + 'static,
    {
        let functoid = constructor.into_functoid();
        let defects = functoid.defects.clone();
        self.element(
            BindingKind::Element,
            Provider::of::<T, R, M>(functoid),
            defects,
            Origin::caller(),
        )
    }

    /// Adds an element that exists already.
    #[track_caller]
    pub fn add_value<V, M>(self, value: V) -> Many<T>
    where
        V: IntoShared<T, M>,
    {
        self.element(
            BindingKind::Element,
            Provider::value::<T>(value.into_shared()),
            Vec::new(),
            Origin::caller(),
        )
    }

    /// Adds an element of the type `I`, made by its [`Component`] implementation.
    #[track_caller]
    pub fn add_type<I, M>(self) -> Many<T>
    where
        I: Component + IntoShared<T, M>,
    {
        let functoid = I::constructor();
        let defects = functoid.defects.clone();
        self.element(
            BindingKind::Element,
            Provider::of::<T, I, _>(functoid),
            defects,
            Origin::caller(),
        )
    }

    /// Adds the component of the unnamed key of `I` as an element, and makes the set depend on
    /// it.
    #[track_caller]
    pub fn add_ref<I, M>(self) -> Many<T>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<T, M>,
    {
        self.element(
            BindingKind::Element,
            reference::<I, T, M>(DIKey::of::<I>(), "ref"),
            Vec::new(),
            Origin::caller(),
        )
    }

    /// Adds the component of the named key of `I` as an element; see [`Many::add_ref`].
    #[track_caller]
    pub fn add_ref_named<I, M>(self, name: impl Into<Arc<str>>) -> Many<T>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<T, M>,
    {
        let target = DIKey::named::<I>(name);
        self.element(
            BindingKind::Element,
            reference::<I, T, M>(target, "ref"),
            Vec::new(),
            Origin::caller(),
        )
    }

    /// Adds the component of the unnamed key of `I` as an element only where the plan needs
    /// that component anyway: through a root or through a dependency that is not weak, and with
    /// a binding in the same module. A weak reference never makes its target necessary.
    #[track_caller]
    pub fn weak<I, M>(self) -> Many<T>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<T, M>,
    {
        let provider = reference::<I, T, M>(DIKey::of::<I>(), "weak");
        self.element(
            BindingKind::WeakElement,
            provider,
            Vec::new(),
            Origin::caller(),
        )
    }

    /// Adds the component of the named key of `I` as a weak element; see [`Many::weak`].
    #[track_caller]
    pub fn weak_named<I, M>(self, name: impl Into<Arc<str>>) -> Many<T>
    where
        I: ?Sized + Send + Sync + 'static,
        Arc<I>: IntoShared<T, M>,
    {
        let provider = reference::<I, T, M>(DIKey::named::<I>(name), "weak");
        self.element(
            BindingKind::WeakElement,
            provider,
            Vec::new(),
            Origin::caller(),
        )
    }

    /// Makes the element added last conditional: it is in the set only when the activation has
    /// all the given choices. A set itself has no condition.
    pub fn tagged(mut self, choices: impl IntoChoices) -> Many<T> {
        match self.elements.last_mut() {
            Some(element) => element.tags.extend(choices.into_choices()),
            None => self.declaration.defects.push(
                "tagged before the first element: a set has no condition, its elements have"
                    .to_string(),
            ),
        }
        self
    }

    /// Attaches a value to the element added last; see [`Make::annotated`].
    pub fn annotated<A: Any + PartialEq + Send + Sync>(mut self, value: A) -> Many<T> {
        match self.elements.last_mut() {
            Some(element) => element.annotations.push(Annotation::new(value)),
            None => self.declaration.annotations.push(Annotation::new(value)),
        }
        self
    }
}

impl<T: ?Sized> IntoBindings for Many<T> {
    fn into_bindings(self) -> Vec<Binding> {
        let mut out = Vec::with_capacity(1 + self.elements.len());
        out.push(self.declaration.seal());
        out.extend(self.elements.into_iter().map(Draft::seal));
        out
    }
}

// ---- modify ----

/// A modification of the component of type `K` that has no function yet; see [`modify`].
#[must_use = "a modification needs its function: call `by`"]
pub struct Modify<K: ?Sized> {
    draft: Draft,
    key: KeyMarker<K>,
}

/// A modification of the component of type `K`; see [`modify`].
#[must_use = "a definition does nothing until it is put into a module"]
pub struct Modification<K: ?Sized> {
    draft: Draft,
    key: KeyMarker<K>,
}

impl<K: ?Sized> Clone for Modification<K> {
    fn clone(&self) -> Modification<K> {
        Modification {
            draft: self.draft.clone(),
            key: self.key,
        }
    }
}

/// Transforms a component that some other binding makes:
///
/// ```
/// # use drist::{modify, module};
/// # #[derive(Clone)] struct Logger { prefix: String }
/// # struct AppName(String);
/// let definitions = module![
///     modify::<Logger>().by(|logger: &Logger, app: &AppName| Logger { prefix: format!("{}[{}]", logger.prefix, app.0) }),
/// ];
/// # let _ = definitions;
/// ```
///
/// The first parameter of the function receives the component as it is so far, and what the
/// function returns replaces it; further parameters are dependencies, as for a constructor. The
/// modifications of a key whose condition the activation satisfies are applied in the order of
/// their definition, after the component was made and before anything receives it. Modifying a
/// key that nothing makes is a planning error.
///
/// A modification replaces the component. A release that the constructor registered stays and
/// runs when the locator is closed, after the original value was replaced and possibly dropped,
/// so a release must own what it needs.
#[track_caller]
pub fn modify<K: ?Sized + Send + Sync + 'static>() -> Modify<K> {
    Modify {
        draft: Draft::new(DIKey::of::<K>(), BindingKind::Modify, Origin::caller()),
        key: KeyMarker::new(),
    }
}

impl<K: ?Sized + Send + Sync + 'static> Modify<K> {
    /// Selects the named component of type `K`.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Modify<K> {
        self.draft.name(name.into());
        self
    }

    /// Makes the modification conditional: it is applied only when the activation has all the
    /// given choices. Repeated calls add to the condition.
    pub fn tagged(mut self, choices: impl IntoChoices) -> Modify<K> {
        self.draft.tags.extend(choices.into_choices());
        self
    }

    /// Gives the function that modifies the component; see [`modify`].
    pub fn by<F, R, P, M>(mut self, modification: F) -> Modification<K>
    where
        F: IntoFunctoid<R, P>,
        P: FirstParam<K>,
        R: Outcome<K, M> + 'static,
    {
        let functoid = modification.into_functoid();
        self.draft.defects.extend(functoid.defects.iter().cloned());
        // a functoid given as a value is not checked by the compiler
        let receives = functoid
            .params
            .first()
            .is_some_and(|p| p.access != Access::OrderOnly && p.key.is::<K>());
        if !receives {
            self.draft.defects.push(format!(
                "the first parameter of {} must receive the {} it modifies",
                functoid.name,
                DIKey::of::<K>()
            ));
        }
        self.draft.provider = Some(Provider::of::<K, R, M>(functoid));
        Modification {
            draft: self.draft,
            key: self.key,
        }
    }
}

impl<K: ?Sized + Send + Sync + 'static> Modification<K> {
    /// Selects the named component of type `K`.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Modification<K> {
        self.draft.name(name.into());
        self
    }

    /// Makes the modification conditional; see [`Modify::tagged`].
    pub fn tagged(mut self, choices: impl IntoChoices) -> Modification<K> {
        self.draft.tags.extend(choices.into_choices());
        self
    }

    /// Attaches a value to the definition, which planning ignores and
    /// [`Binding::annotation`] reads back.
    pub fn annotated<A: Any + PartialEq + Send + Sync>(mut self, value: A) -> Modification<K> {
        self.draft.annotations.push(Annotation::new(value));
        self
    }

    /// Declares a further dependency: the component of `T` is made before the modification is
    /// applied and is not passed to it. A key that the modification depends on already adds
    /// nothing.
    pub fn add_dependency<T: ?Sized + Send + Sync + 'static>(self) -> Modification<K> {
        self.add_dependency_key(DIKey::of::<T>())
    }

    /// Declares a further dependency on a named component; see
    /// [`Modification::add_dependency`].
    pub fn add_dependency_named<T: ?Sized + Send + Sync + 'static>(
        self,
        name: impl Into<Arc<str>>,
    ) -> Modification<K> {
        self.add_dependency_key(DIKey::named::<T>(name))
    }

    /// Declares a further dependency on the component of a key; see
    /// [`Modification::add_dependency`].
    pub fn add_dependency_key(mut self, key: DIKey) -> Modification<K> {
        if let Some(provider) = &mut self.draft.provider {
            provider.add_dependency(key);
        }
        self
    }
}

impl<K: ?Sized> IntoBindings for Modification<K> {
    fn into_bindings(self) -> Vec<Binding> {
        let mut draft = self.draft;
        // the first parameter is the component itself, under whatever name the key has now
        let key = draft.key.clone();
        if let Some(first) = draft.provider.as_mut().and_then(|p| p.params.first_mut()) {
            first.key = key;
        }
        vec![draft.seal()]
    }
}

// ---- make_subcontext ----

/// The binding of a [`Subcontext`] of `T`; see [`make_subcontext`].
#[must_use = "a definition does nothing until it is put into a module"]
pub struct MakeSubcontext<T: ?Sized> {
    draft: Draft,
    def: SubcontextDef,
    /// What is wrong with the extracting function; a later one replaces it with its mistakes.
    extract_defects: Vec<String>,
    result: KeyMarker<T>,
}

impl<T: ?Sized> Clone for MakeSubcontext<T> {
    fn clone(&self) -> MakeSubcontext<T> {
        MakeSubcontext {
            draft: self.draft.clone(),
            def: self.def.clone(),
            extract_defects: self.extract_defects.clone(),
            result: self.result,
        }
    }
}

/// Binds the component [`Subcontext<T>`]: something that makes a `T` on demand from the given
/// module, any number of times, each time with components of its own.
///
/// ```
/// # use drist::{make, make_subcontext, module};
/// # struct Request; struct Handler;
/// # impl Handler { fn new(_: &Request) -> Handler { Handler } }
/// let per_request = module![make::<Handler>().from(Handler::new)];
/// let app = module![make_subcontext::<Handler>(per_request).local::<Request>()];
/// # let _ = app;
/// ```
///
/// A run produces the `T` that the module binds, or what the function given to
/// [`MakeSubcontext::extract_with`] computes from components of the module. A key that the
/// module does not bind and that is not a local dependency is taken from where the subcontext
/// is bound: it is made once and shared by all runs. Inside its own module the subcontext
/// itself is available, so a component of a run can start further runs.
///
/// The module of a subcontext is planned and verified together with the module around it, under
/// the same activation.
///
/// Subcontexts can be nested: the module of a subcontext may bind further subcontexts.
/// Validating, planning, verifying and dropping a module recurse once per level of nesting, so
/// the depth of nesting is limited by the stack of the thread that does it.
#[track_caller]
pub fn make_subcontext<T: ?Sized + Send + Sync + 'static>(
    module: impl Into<Module>,
) -> MakeSubcontext<T> {
    let origin = Origin::caller();
    let def = SubcontextDef {
        module: module.into(),
        locals: Vec::new(),
        result: DIKey::of::<T>(),
        extract: None,
        origin,
        wrap: Subcontext::<T>::wrap,
    };
    MakeSubcontext {
        draft: Draft::new(DIKey::of::<Subcontext<T>>(), BindingKind::Make, origin),
        def,
        extract_defects: Vec::new(),
        result: KeyMarker::new(),
    }
}

impl<T: ?Sized + Send + Sync + 'static> MakeSubcontext<T> {
    /// Gives the key of the subcontext a name.
    pub fn named(mut self, name: impl Into<Arc<str>>) -> MakeSubcontext<T> {
        self.draft.name(name.into());
        self
    }

    /// Makes the binding conditional: it applies only when the activation has all the given
    /// choices. The bindings inside the module of the subcontext have their own conditions.
    pub fn tagged(mut self, choices: impl IntoChoices) -> MakeSubcontext<T> {
        self.draft.tags.extend(choices.into_choices());
        self
    }

    /// Declares that the caller of every run supplies the component of the unnamed key of `L`.
    /// Planning and verification know it as available inside the subcontext; it is never looked
    /// for outside. Declaring a key again changes nothing.
    pub fn local<L: ?Sized + Send + Sync + 'static>(self) -> MakeSubcontext<T> {
        self.local_key(DIKey::of::<L>())
    }

    /// Declares a named local dependency; see [`MakeSubcontext::local`].
    pub fn local_named<L: ?Sized + Send + Sync + 'static>(
        self,
        name: impl Into<Arc<str>>,
    ) -> MakeSubcontext<T> {
        self.local_key(DIKey::named::<L>(name))
    }

    fn local_key(mut self, key: DIKey) -> MakeSubcontext<T> {
        if !self.def.locals.contains(&key) {
            self.def.locals.push(key);
        }
        self
    }

    /// Gives the function that computes the `T` of a run from components of the subcontext. It
    /// is a constructor like any other. Without it a run produces the component of the unnamed
    /// key of `T`.
    pub fn extract_with<F, R, P, M>(mut self, extractor: F) -> MakeSubcontext<T>
    where
        F: IntoFunctoid<R, P>,
        R: Outcome<T, M> + 'static,
    {
        let functoid = extractor.into_functoid();
        self.extract_defects = functoid
            .defects
            .iter()
            .map(|d| format!("extract_with: {d}"))
            .collect();
        self.def.extract = Some(Provider::of::<T, R, M>(functoid));
        self
    }
}

impl<T: ?Sized> IntoBindings for MakeSubcontext<T> {
    fn into_bindings(self) -> Vec<Binding> {
        let mut draft = self.draft;
        draft.defects.extend(self.extract_defects);
        draft.sub = Some(self.def);
        vec![draft.seal()]
    }
}
