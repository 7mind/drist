//! Bindings: single definitions of a module.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use crate::axis::{Choice, choices_string};
use crate::component::{BoxError, BoxFuture, Erased, Outcome, Release, Settled, erase};
use crate::functoid::{
    Args, Functoid, Identity, ParamInfo, add_dependency, signature, unique_keys,
};
use crate::key::DIKey;
use crate::module::Module;
use crate::subcontext::SubcontextDef;

/// Where a definition was written: the file, the line and the column of the call that made it.
///
/// It prints as `file:line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Origin {
    file: &'static str,
    line: u32,
    column: u32,
}

impl Origin {
    /// The position of the caller of the function that calls this one with `#[track_caller]`.
    #[track_caller]
    pub(crate) fn caller() -> Origin {
        let location = std::panic::Location::caller();
        Origin {
            file: location.file(),
            line: location.line(),
            column: location.column(),
        }
    }

    /// The file, as the compiler names it.
    pub fn file(&self) -> &'static str {
        self.file
    }

    /// The line, from 1.
    pub fn line(&self) -> u32 {
        self.line
    }

    /// The column, from 1.
    pub fn column(&self) -> u32 {
        self.column
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// What a binding does to its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BindingKind {
    /// Provides the component of a key.
    Make,
    /// Declares that a key is a set, assembled from the element bindings that are active. A set
    /// without active elements is empty.
    Set,
    /// Adds one element to a set.
    Element,
    /// Refers to a component as an element only if something else needs that component.
    WeakElement,
    /// Transforms the component of a key after it was made.
    Modify,
}

impl fmt::Display for BindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BindingKind::Make => "make",
            BindingKind::Set => "set",
            BindingKind::Element => "element",
            BindingKind::WeakElement => "weak element",
            BindingKind::Modify => "modify",
        })
    }
}

/// A component as a provider made it, without its type.
pub(crate) struct MadeErased {
    pub value: Erased,
    pub release: Option<Release>,
}

/// What a provider gives when it is called: a component, a failure, or a future of either.
pub(crate) enum Produced {
    Ready(Result<MadeErased, BoxError>),
    Pending(BoxFuture<Result<MadeErased, BoxError>>),
}

pub(crate) type ProviderCall = Arc<dyn for<'a> Fn(Args<'a>) -> Produced + Send + Sync>;

/// A function together with what it needs, producing the component of a key without its type:
/// what a binding holds.
#[derive(Clone)]
pub(crate) struct Provider {
    pub params: Vec<ParamInfo>,
    /// How many of the parameters, from the first, the function receives.
    pub passed: usize,
    pub name: Arc<str>,
    pub is_async: bool,
    pub identity: Identity,
    pub call: ProviderCall,
}

impl Provider {
    /// The provider of the component `K` from a functoid whose result can become one.
    pub fn of<K, R, M>(functoid: Functoid<R>) -> Provider
    where
        K: ?Sized + Send + Sync + 'static,
        R: Outcome<K, M> + 'static,
    {
        let Functoid {
            params,
            passed,
            name,
            identity,
            defects: _,
            call,
        } = functoid;
        let call: ProviderCall = Arc::new(move |args| match call(args).settle() {
            Settled::Ready(made) => Produced::Ready(made.map(|m| MadeErased {
                value: erase(m.value),
                release: m.release,
            })),
            Settled::Pending(future) => Produced::Pending(Box::pin(async move {
                future.await.map(|m| MadeErased {
                    value: erase(m.value),
                    release: m.release,
                })
            })),
        });
        Provider {
            params,
            passed,
            name,
            is_async: R::ASYNC,
            identity,
            call,
        }
    }

    /// The provider that hands out a component that exists already.
    pub fn value<K: ?Sized + Send + Sync + 'static>(component: Arc<K>) -> Provider {
        let identity = Identity::of_allocation(&component);
        let erased = erase(component);
        Provider {
            params: Vec::new(),
            passed: 0,
            name: Arc::from("value"),
            is_async: false,
            identity,
            call: Arc::new(move |_| {
                Produced::Ready(Ok(MadeErased {
                    value: Arc::clone(&erased),
                    release: None,
                }))
            }),
        }
    }

    /// The keys the provider needs, each once, in the order of their first occurrence.
    pub fn dependencies(&self) -> Vec<DIKey> {
        unique_keys(self.params.iter().map(|p| p.key.clone()))
    }

    pub fn signature(&self) -> String {
        signature(&self.name, &self.params)
    }

    /// Adds a dependency that is made first and not passed, unless the key is among the
    /// parameters already.
    pub fn add_dependency(&mut self, key: DIKey) {
        add_dependency(&mut self.params, key);
    }

    /// Calls the function with the components of its parameters, in order.
    pub fn produce(&self, arguments: &[Erased]) -> Produced {
        (self.call)(Args::new(&arguments[..self.passed]))
    }
}

/// A value attached to a definition, which planning ignores and tools read back.
#[derive(Clone)]
pub(crate) struct Annotation {
    value: Arc<dyn Any + Send + Sync>,
    same: fn(&(dyn Any + Send + Sync), &(dyn Any + Send + Sync)) -> bool,
}

impl Annotation {
    pub fn new<A: Any + PartialEq + Send + Sync>(value: A) -> Annotation {
        Annotation {
            value: Arc::new(value),
            same: |a, b| match (a.downcast_ref::<A>(), b.downcast_ref::<A>()) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            },
        }
    }

    pub fn get<A: Any>(&self) -> Option<&A> {
        self.value.downcast_ref::<A>()
    }

    fn same_as(&self, other: &Annotation) -> bool {
        (self.same)(&*self.value, &*other.value)
    }
}

/// How the set of a declaration is assembled from the components of its elements.
pub(crate) type SetAssembler = fn(&[Erased]) -> Erased;

pub(crate) struct BindingData {
    pub key: DIKey,
    pub kind: BindingKind,
    /// A conjunction of choices, each once.
    pub tags: Vec<Choice>,
    /// `None` for the declaration of a set, for a subcontext and for a faulty definition.
    pub provider: Option<Provider>,
    pub origin: Origin,
    pub annotations: Vec<Annotation>,
    /// What is wrong with the definition.
    pub defects: Vec<String>,
    /// Set for the binding of a subcontext.
    pub sub: Option<SubcontextDef>,
    /// Set for the declaration and for the elements of a set.
    pub assemble: Option<SetAssembler>,
}

/// One definition of a module: a key, what it does to the key, the choices it is tagged with,
/// and what makes the component.
///
/// Two bindings are equal when they are the same definition: the same kind, key, tags and
/// annotations, and the same implementation. An implementation without state is the same
/// wherever it is written: a function, and a closure whose captures have no size, which
/// includes one that captures nothing. One with state is the same only as that instance: a
/// closure that captures something of non-zero size, a function pointer, a value. A module
/// holds equal bindings once, so a module that a function builds can be included from several
/// places.
///
/// It prints on one line:
/// `make dyn Repository {repo:prod} := Postgres::connect(&Config) (src/main.rs:45)`.
#[derive(Clone)]
pub struct Binding(pub(crate) Arc<BindingData>);

impl Binding {
    /// The key the binding is for. For an element it is the key of the set.
    pub fn key(&self) -> &DIKey {
        &self.0.key
    }

    /// What the binding does to its key.
    pub fn kind(&self) -> BindingKind {
        self.0.kind
    }

    /// The condition of the binding: a conjunction of choices. A binding without tags applies
    /// under every activation.
    pub fn tags(&self) -> &[Choice] {
        &self.0.tags
    }

    /// Where the binding was defined.
    pub fn origin(&self) -> Origin {
        self.0.origin
    }

    /// The parameters of what makes the component, in order; empty for the declaration of a
    /// set.
    pub fn params(&self) -> &[ParamInfo] {
        self.0
            .provider
            .as_ref()
            .map_or(&[], |p| p.params.as_slice())
    }

    /// The keys the binding needs, each once.
    pub fn dependencies(&self) -> Vec<DIKey> {
        self.0
            .provider
            .as_ref()
            .map_or_else(Vec::new, Provider::dependencies)
    }

    /// The name of the function that makes the component, if the binding has one.
    pub fn implementation(&self) -> Option<&str> {
        self.0.provider.as_ref().map(|p| &*p.name)
    }

    /// Whether making the component, or releasing it, must be awaited.
    pub fn is_async(&self) -> bool {
        self.0.provider.as_ref().is_some_and(|p| p.is_async)
    }

    /// The first value of type `A` that was attached to the definition with `annotated`, if
    /// any.
    pub fn annotation<A: Any>(&self) -> Option<&A> {
        self.annotations::<A>().next()
    }

    /// The values of type `A` that were attached to the definition with `annotated`, in the
    /// order in which they were attached.
    pub fn annotations<A: Any>(&self) -> impl Iterator<Item = &A> {
        self.0.annotations.iter().filter_map(Annotation::get::<A>)
    }

    /// The module and the local dependencies of the binding of a subcontext; `None` for every
    /// other binding.
    pub fn subcontext(&self) -> Option<(&Module, &[DIKey])> {
        self.0
            .sub
            .as_ref()
            .map(|s| (&s.module, s.locals.as_slice()))
    }

    /// What is wrong with the definition; empty for a sound one.
    pub fn defects(&self) -> &[String] {
        &self.0.defects
    }

    pub(crate) fn provider(&self) -> Option<&Provider> {
        self.0.provider.as_ref()
    }

    /// What makes the component: `Postgres::connect(&Config)`.
    pub(crate) fn describe_body(&self) -> String {
        match (&self.0.sub, &self.0.provider) {
            (Some(sub), _) => sub.describe(),
            (None, Some(provider)) => provider.signature(),
            (None, None) => String::new(),
        }
    }

    /// What makes the component, with where it was defined: `Postgres::connect(&Config) (src/main.rs:45)`.
    pub(crate) fn describe_with_origin(&self) -> String {
        format!("{} ({})", self.describe_body(), self.0.origin)
    }

    /// The binding without its position: `make Config := value`.
    pub(crate) fn describe(&self) -> String {
        let mut out = format!("{} {}", self.0.kind, self.0.key);
        if !self.0.tags.is_empty() {
            out.push_str(&format!(" {{{}}}", choices_string(&self.0.tags)));
        }
        if !self.0.defects.is_empty() {
            out.push_str(&format!(" !! {}", self.0.defects.join("; ")));
        } else {
            let body = self.describe_body();
            if !body.is_empty() {
                out.push_str(&format!(" := {body}"));
            }
        }
        out
    }
}

fn same_tags(a: &[Choice], b: &[Choice]) -> bool {
    a.len() == b.len() && a.iter().all(|c| b.contains(c))
}

impl PartialEq for Binding {
    fn eq(&self, other: &Binding) -> bool {
        if Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        let (a, b) = (&*self.0, &*other.0);
        let same_provider = match (&a.provider, &b.provider) {
            (Some(p), Some(q)) => p.identity == q.identity && p.params == q.params,
            (None, None) => true,
            _ => false,
        };
        let same_sub = match (&a.sub, &b.sub) {
            (Some(s), Some(t)) => s.same_as(t),
            (None, None) => true,
            _ => false,
        };
        a.kind == b.kind
            && a.key == b.key
            && same_tags(&a.tags, &b.tags)
            && same_provider
            && same_sub
            && a.defects == b.defects
            && a.annotations.len() == b.annotations.len()
            && a.annotations
                .iter()
                .zip(&b.annotations)
                .all(|(x, y)| x.same_as(y))
    }
}

impl Eq for Binding {}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.describe(), self.0.origin)
    }
}

impl fmt::Debug for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
