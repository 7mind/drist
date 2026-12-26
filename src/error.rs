//! The errors of definitions.

use std::fmt;

use crate::binding::Origin;
use crate::key::DIKey;

/// A mistake in a definition that the compiler could not catch: a parameter position that a
/// constructor does not have, two choices of one axis on one binding, a key that is bound both
/// as a single component and as a set.
///
/// Such a mistake does not panic where it is made. It is kept with the position of the
/// definition and reported, with all the others, by [`Module::validate`](crate::Module::validate),
/// by planning and by verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionError {
    /// The key of the faulty binding, if the mistake belongs to one.
    pub key: Option<DIKey>,
    /// Where the faulty definition was written, if it has a position.
    pub origin: Option<Origin>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(origin) = &self.origin {
            write!(f, "{origin}: ")?;
        }
        if let Some(key) = &self.key {
            write!(f, "binding of {key}: ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for DefinitionError {}

/// The mistakes in the definitions of a module, all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionErrors(pub Vec<DefinitionError>);

impl fmt::Display for DefinitionErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.0.iter().map(DefinitionError::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}

impl std::error::Error for DefinitionErrors {}
