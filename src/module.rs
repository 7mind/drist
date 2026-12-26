//! Modules: immutable collections of bindings.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::axis::{AxisInfo, AxisSpace};
use crate::binding::{Binding, BindingKind};
use crate::dsl::IntoBindings;
use crate::error::{DefinitionError, DefinitionErrors};
use crate::key::DIKey;

/// An ordered collection of bindings. It describes a family of object graphs: which of its
/// bindings take part depends on the activation and on the roots a plan is made for.
///
/// A module is an immutable value that is cheap to clone. Composing modules creates new ones
/// and leaves the operands as they were. A module is written with [`module!`](crate::module!):
///
/// ```
/// use drist::{make, module, Module};
///
/// struct Config { url: String }
///
/// fn settings() -> Module {
///     module![make::<Config>().from(|| Config { url: "db".to_string() })]
/// }
///
/// // a module may include other modules; a definition that arrives twice is there once
/// let app = module![settings(), settings(), make::<String>().from(|config: &Config| config.url.clone())];
/// assert_eq!(app.bindings().len(), 2);
/// ```
#[derive(Clone, Default)]
pub struct Module {
    data: Arc<ModuleData>,
}

#[derive(Clone, Default)]
struct ModuleData {
    bindings: Vec<Binding>,
    /// The positions of the bindings of every key.
    by_key: HashMap<DIKey, Vec<usize>>,
}

impl ModuleData {
    fn contains(&self, binding: &Binding) -> bool {
        self.by_key
            .get(binding.key())
            .is_some_and(|at| at.iter().any(|&i| self.bindings[i] == *binding))
    }

    fn push(&mut self, binding: Binding) {
        if self.contains(&binding) {
            return;
        }
        self.by_key
            .entry(binding.key().clone())
            .or_default()
            .push(self.bindings.len());
        self.bindings.push(binding);
    }
}

/// Builds a [`Module`] from definitions and other modules, in the given order:
///
/// ```
/// # use drist::{make, many, module};
/// # struct Config; struct Service;
/// # impl Service { fn new(_: &Config) -> Service { Service } }
/// let app = module![
///     make::<Config>().from(|| Config),
///     make::<Service>().from(Service::new),
///     many::<String>().add_value("a".to_string()),
/// ];
/// # let _ = app;
/// ```
///
/// A definition that occurs several times, for example because two included modules both
/// include a third, is taken once, at its first position; see [`Binding`] for when two
/// definitions are the same. Two different definitions of one key are both kept: which of them
/// applies, or that they conflict, is decided when a plan is made.
#[macro_export]
macro_rules! module {
    ($($part:expr),* $(,)?) => {
        $crate::Module::new()$(.with($part))*
    };
}

impl Module {
    /// The module without bindings.
    pub fn new() -> Module {
        Module::default()
    }

    /// The module with a further definition, or with the bindings of another module, at its end.
    #[must_use = "a module is a value: `with` returns the new module"]
    pub fn with(mut self, part: impl IntoBindings) -> Module {
        let data = Arc::make_mut(&mut self.data);
        for binding in part.into_bindings() {
            data.push(binding);
        }
        self
    }

    /// The module in which the definitions of `over` replace those of the receiver.
    ///
    /// Replacement is by key: when `over` makes a key or declares it as a set, every such
    /// binding of the receiver for that key is dropped, with all its tagged variants. Set
    /// elements and modifications are not replaced: those of `over` are added after those of
    /// the receiver. The declaration of a set is replaced only by a declaration: a key that
    /// `over` binds as a single component keeps it, and is then a key bound both as a set and
    /// as a single component, which [`Module::validate`] reports.
    #[must_use = "a module is a value: `overridden_by` returns the new module"]
    pub fn overridden_by(&self, over: impl Into<Module>) -> Module {
        let over = over.into();
        let replaces = |binding: &Binding, by: &Binding| match binding.kind() {
            BindingKind::Make => matches!(by.kind(), BindingKind::Make | BindingKind::Set),
            BindingKind::Set => by.kind() == BindingKind::Set,
            _ => false,
        };
        let mut out = ModuleData::default();
        for binding in self.bindings() {
            // A faulty definition is never dropped: its mistake must be reported. A definition
            // that `over` has too stays where it is, so that overriding twice changes nothing.
            let replaced = binding.defects().is_empty()
                && !over.data.contains(binding)
                && over
                    .bindings_of(binding.key())
                    .any(|by| replaces(binding, by));
            if !replaced {
                out.push(binding.clone());
            }
        }
        for binding in over.bindings() {
            out.push(binding.clone());
        }
        Module {
            data: Arc::new(out),
        }
    }

    /// The bindings of the module, in order.
    pub fn bindings(&self) -> &[Binding] {
        &self.data.bindings
    }

    /// Whether the module has no bindings.
    pub fn is_empty(&self) -> bool {
        self.data.bindings.is_empty()
    }

    pub(crate) fn bindings_of<'a>(&'a self, key: &DIKey) -> impl Iterator<Item = &'a Binding> + 'a {
        self.data
            .by_key
            .get(key)
            .into_iter()
            .flatten()
            .map(|&i| &self.data.bindings[i])
    }

    /// The keys that the module binds, each once, in the order of their first binding.
    pub fn keys(&self) -> Vec<DIKey> {
        let mut out: Vec<DIKey> = Vec::new();
        let mut seen: HashMap<&DIKey, ()> = HashMap::new();
        for binding in self.bindings() {
            if seen.insert(binding.key(), ()).is_none() {
                out.push(binding.key().clone());
            }
        }
        out
    }

    /// The axes that the bindings of the module, and of the modules of its subcontexts, are
    /// tagged with, in the order of their first occurrence. An axis that is declared wrongly
    /// (it has no choices, say) is reported by [`Module::validate`] and is not listed.
    pub fn axes(&self) -> Vec<AxisInfo> {
        let mut space = AxisSpace::default();
        self.definition_errors(&mut space);
        space
            .axes
            .into_iter()
            .filter(|axis| !space.faulty.contains(axis))
            .collect()
    }

    /// Reports the mistakes in the definitions of the module and of the modules of its
    /// subcontexts: faulty bindings, keys that are bound both as a set and as a single
    /// component, modifications of sets, and axes that are declared wrongly.
    ///
    /// It does not look at activations or roots. That a binding is missing, ambiguous or part
    /// of a cycle is found by planning and by verification.
    pub fn validate(&self) -> Result<(), DefinitionErrors> {
        let mut space = AxisSpace::default();
        let mut errors = self.definition_errors(&mut space);
        errors.extend(axis_errors(&space));
        if errors.is_empty() {
            Ok(())
        } else {
            Err(DefinitionErrors(errors))
        }
    }

    /// Lists the mistakes of the bindings and registers the axes of the module in `space`,
    /// which collects the mistakes of the axes itself.
    pub(crate) fn definition_errors(&self, space: &mut AxisSpace) -> Vec<DefinitionError> {
        let mut errors = Vec::new();
        for binding in self.bindings() {
            space.add(binding.tags());
            for defect in binding.defects() {
                errors.push(DefinitionError {
                    key: Some(binding.key().clone()),
                    origin: Some(binding.origin()),
                    message: defect.clone(),
                });
            }
            if let Some((module, _)) = binding.subcontext() {
                errors.extend(module.definition_errors(space));
            }
        }
        // in the order of the bindings, once per key
        for key in self.keys() {
            let first_of =
                |wanted: fn(BindingKind) -> bool| self.bindings_of(&key).find(|b| wanted(b.kind()));
            let Some(set) = first_of(|k| {
                matches!(
                    k,
                    BindingKind::Set | BindingKind::Element | BindingKind::WeakElement
                )
            }) else {
                continue;
            };
            if let Some(single) = first_of(|k| k == BindingKind::Make) {
                errors.push(DefinitionError {
                    key: Some(key.clone()),
                    origin: Some(single.origin()),
                    message: format!(
                        "the key is bound as a single component here and as a set at {}",
                        set.origin()
                    ),
                });
            }
            if let Some(modification) = first_of(|k| k == BindingKind::Modify) {
                errors.push(DefinitionError {
                    key: Some(key.clone()),
                    origin: Some(modification.origin()),
                    message: format!(
                        "a set cannot be modified (the set is declared at {}): add an element instead",
                        set.origin()
                    ),
                });
            }
        }
        errors
    }
}

pub(crate) fn axis_errors(space: &AxisSpace) -> Vec<DefinitionError> {
    space
        .defects
        .iter()
        .map(|defect| DefinitionError {
            key: None,
            origin: None,
            message: defect.clone(),
        })
        .collect()
}

impl PartialEq for Module {
    fn eq(&self, other: &Module) -> bool {
        Arc::ptr_eq(&self.data, &other.data) || self.data.bindings == other.data.bindings
    }
}

impl Eq for Module {}

impl From<&Module> for Module {
    fn from(module: &Module) -> Module {
        module.clone()
    }
}

impl IntoBindings for Module {
    fn into_bindings(self) -> Vec<Binding> {
        self.data.bindings.clone()
    }
}

impl IntoBindings for &Module {
    fn into_bindings(self) -> Vec<Binding> {
        self.data.bindings.clone()
    }
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.bindings().iter().map(Binding::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
