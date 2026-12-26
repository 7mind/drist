//! Sets: components that are assembled from elements bound one by one.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use crate::component::{Erased, erase, unerase};

/// The component that [`many`](crate::many) binds: the elements of type `T` that the activation
/// selects, in the order of their definition.
///
/// A set is asked for like any component, as `&Set<T>` or `Arc<Set<T>>`, and reads as a slice
/// of shared handles:
///
/// ```
/// use std::sync::Arc;
/// use drist::Set;
///
/// fn describe(checks: &Set<String>) -> String {
///     checks.iter().map(|check| check.as_str()).collect::<Vec<_>>().join(", ")
/// }
/// # let _ = describe;
/// ```
pub struct Set<T: ?Sized> {
    items: Vec<Arc<T>>,
}

impl<T: ?Sized> Set<T> {
    /// A set of the given elements, for tests and for code that takes a `Set`.
    pub fn of(items: impl IntoIterator<Item = Arc<T>>) -> Set<T> {
        Set {
            items: items.into_iter().collect(),
        }
    }
}

impl<T: ?Sized + Send + Sync + 'static> Set<T> {
    /// Assembles the set from its elements, each the component that an element binding made.
    pub(crate) fn assemble(elements: &[Erased]) -> Erased {
        erase(Arc::new(Set {
            items: elements
                .iter()
                .map(|e| Arc::clone(unerase::<T>(e)))
                .collect(),
        }))
    }
}

impl<T: ?Sized> Deref for Set<T> {
    type Target = [Arc<T>];
    fn deref(&self) -> &[Arc<T>] {
        &self.items
    }
}

impl<'a, T: ?Sized> IntoIterator for &'a Set<T> {
    type Item = &'a Arc<T>;
    type IntoIter = std::slice::Iter<'a, Arc<T>>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

impl<T: ?Sized> Clone for Set<T> {
    fn clone(&self) -> Set<T> {
        Set {
            items: self.items.clone(),
        }
    }
}

impl<T: ?Sized> Default for Set<T> {
    fn default() -> Set<T> {
        Set { items: Vec::new() }
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for Set<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.items.iter()).finish()
    }
}
