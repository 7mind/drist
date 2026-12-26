//! Keys: what identifies a component.

use std::any::TypeId;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Identifies a component: its type and, optionally, a name that tells apart several components
/// of one type.
///
/// The type of a key is the type a component is asked for by: `Config`, `dyn Repository`,
/// `Set<dyn HealthCheck>`. An interface and its implementation, and a type and a reference to
/// it, are different types and so different keys.
///
/// A key prints as `Type` or `Type@name`, with the module paths of the type left out; the
/// alternate form `{:#}` prints the paths.
#[derive(Clone)]
pub struct DIKey {
    type_id: TypeId,
    type_name: &'static str,
    name: Option<Arc<str>>,
}

impl DIKey {
    /// The unnamed key of the type `T`.
    pub fn of<T: ?Sized + 'static>() -> DIKey {
        DIKey {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            name: None,
        }
    }

    /// The key of the type `T` with a name.
    pub fn named<T: ?Sized + 'static>(name: impl Into<Arc<str>>) -> DIKey {
        DIKey::of::<T>().with_name(name)
    }

    /// The key of the same type with the given name.
    pub fn with_name(mut self, name: impl Into<Arc<str>>) -> DIKey {
        self.name = Some(name.into());
        self
    }

    /// The identifier of the type of the key.
    pub fn type_id(&self) -> TypeId {
        self.type_id
    }

    /// The name of the type of the key, with its module paths.
    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// The name of the key, if it has one.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Whether the key is of the type `T`, whatever its name.
    pub fn is<T: ?Sized + 'static>(&self) -> bool {
        self.type_id == TypeId::of::<T>()
    }

    pub(crate) fn name_arc(&self) -> Option<Arc<str>> {
        self.name.clone()
    }

    pub(crate) fn with_name_of(mut self, other: &DIKey) -> DIKey {
        self.name = other.name.clone();
        self
    }
}

impl PartialEq for DIKey {
    fn eq(&self, other: &DIKey) -> bool {
        self.type_id == other.type_id && self.name == other.name
    }
}

impl Eq for DIKey {}

impl Hash for DIKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.type_id.hash(state);
        self.name.hash(state);
    }
}

impl fmt::Display for DIKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            f.write_str(self.type_name)?;
        } else {
            f.write_str(&short_type_name(self.type_name))?;
        }
        match &self.name {
            Some(name) => write!(f, "@{name}"),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for DIKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DIKey({self:#})")
    }
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Renders the name of a type without the module paths of the types in it:
/// `alloc::sync::Arc<dyn shop::Repository>` becomes `Arc<dyn Repository>`.
pub(crate) fn short_type_name(full: &str) -> String {
    let mut out = String::with_capacity(full.len());
    // the path segment being read; it is dropped when "::" follows it
    let mut segment = String::new();
    let mut chars = full.chars().peekable();
    while let Some(c) = chars.next() {
        if is_identifier_char(c) {
            segment.push(c);
        } else if c == ':' && chars.peek() == Some(&':') {
            chars.next();
            segment.clear();
        } else {
            out.push_str(&segment);
            segment.clear();
            out.push(c);
        }
    }
    out.push_str(&segment);
    out
}

/// Renders the name of a function as its last two path segments, with the types in it
/// shortened: `shop::repo::Postgres::connect` becomes `Postgres::connect`, and a closure in the
/// function `shop::app` becomes `app::{{closure}}`.
pub(crate) fn short_function_name(full: &str) -> String {
    // the last "::" outside angle brackets separates the name from what holds it
    let mut depth = 0usize;
    let mut split = None;
    let bytes = full.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => depth = depth.saturating_sub(1),
            b':' if depth == 0 && bytes.get(i + 1) == Some(&b':') => split = Some(i),
            _ => {}
        }
    }
    let Some(at) = split else {
        return short_type_name(full);
    };
    let (holder, name) = (&full[..at], &full[at + 2..]);
    let holder = short_type_name(holder);
    // a closure is named after the function that defines it, without the braces of the compiler
    let name = short_type_name(name);
    format!("{holder}::{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Shape {}
    struct Circle;

    #[test]
    fn a_key_is_its_type_and_its_name() {
        let plain = DIKey::of::<Circle>();
        let named = DIKey::named::<Circle>("unit");
        assert_eq!(plain, DIKey::of::<Circle>());
        assert_ne!(plain, named);
        assert_eq!(named, DIKey::of::<Circle>().with_name("unit"));
        assert_ne!(named, DIKey::named::<Circle>("other"));
        // an interface and its implementation are different keys
        assert_ne!(DIKey::of::<dyn Shape>(), plain);
        assert!(named.is::<Circle>());
        assert!(!named.is::<dyn Shape>());
    }

    #[test]
    fn type_names_lose_their_paths() {
        let cases = [
            (
                "alloc::sync::Arc<dyn shop::repo::Repository>",
                "Arc<dyn Repository>",
            ),
            ("shop::Config", "Config"),
            ("str", "str"),
            (
                "drist::set::Set<dyn shop::checks::HealthCheck>",
                "Set<dyn HealthCheck>",
            ),
            ("(alloc::string::String, u16)", "(String, u16)"),
            (
                "dyn core::ops::function::Fn(alloc::string::String) -> shop::Letter + core::marker::Send",
                "dyn Fn(String) -> Letter + Send",
            ),
            ("&'static [shop::a::B; 3]", "&'static [B; 3]"),
        ];
        for (full, short) in cases {
            assert_eq!(short_type_name(full), short, "{full}");
        }
    }

    #[test]
    fn function_names_keep_what_holds_them() {
        let cases = [
            ("shop::repo::Postgres::connect", "Postgres::connect"),
            ("shop::app::{{closure}}", "app::{{closure}}"),
            ("shop::main", "shop::main"),
            ("lonely", "lonely"),
            (
                "<shop::Postgres as shop::Repository>::describe",
                "<Postgres as Repository>::describe",
            ),
        ];
        for (full, short) in cases {
            assert_eq!(short_function_name(full), short, "{full}");
        }
    }
}
