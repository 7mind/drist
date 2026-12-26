//! Subcontexts: parts of the graph that are made anew for every run.

use std::sync::Arc;

use crate::binding::Provider;
use crate::component::{Erased, KeyMarker, erase};
use crate::key::DIKey;
use crate::module::Module;

/// What the binding of a subcontext adds to an ordinary binding.
#[derive(Clone)]
pub(crate) struct SubcontextDef {
    pub module: Module,
    /// The keys that the caller of a run supplies.
    pub locals: Vec<DIKey>,
    /// The key of what a run produces.
    pub result: DIKey,
    /// Computes what a run produces from components of the run; without it a run produces the
    /// component of `result`.
    pub extract: Option<Provider>,
    /// Wraps the subcontext of one locator into the component of the binding.
    pub wrap: fn(Arc<SubcontextCore>) -> Erased,
}

impl SubcontextDef {
    /// The keys that a run needs in the end.
    pub fn roots(&self) -> Vec<DIKey> {
        match &self.extract {
            Some(extract) => extract.dependencies(),
            None => vec![self.result.clone()],
        }
    }

    pub fn same_as(&self, other: &SubcontextDef) -> bool {
        let same_extract = match (&self.extract, &other.extract) {
            (Some(a), Some(b)) => a.identity == b.identity && a.params == b.params,
            (None, None) => true,
            _ => false,
        };
        self.result == other.result
            && same_extract
            && self.locals.len() == other.locals.len()
            && self.locals.iter().all(|l| other.locals.contains(l))
            && self.module == other.module
    }

    pub fn describe(&self) -> String {
        let mut out = format!("subcontext of {}", self.result);
        if !self.locals.is_empty() {
            let locals: Vec<String> = self.locals.iter().map(DIKey::to_string).collect();
            out.push_str(&format!(" (local: {})", locals.join(", ")));
        }
        out
    }
}

/// The subcontext of one locator: filled in when the locator is produced.
pub(crate) struct SubcontextCore {}

/// Makes a `T` on demand, any number of times, each time with components of its own.
pub struct Subcontext<T: ?Sized> {
    #[allow(dead_code)]
    core: Arc<SubcontextCore>,
    result: KeyMarker<T>,
}

impl<T: ?Sized + Send + Sync + 'static> Subcontext<T> {
    pub(crate) fn wrap(core: Arc<SubcontextCore>) -> Erased {
        erase(Arc::new(Subcontext::<T> {
            core,
            result: KeyMarker::new(),
        }))
    }
}
