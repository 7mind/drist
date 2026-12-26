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

use crate::binding::Binding;
use crate::component::{BoxError, dispose};
use crate::issue::PlanningError;
use crate::verify::Report;

/// A panic of a release function, kept as an error so that the other releases still run.
#[derive(Debug)]
pub struct PanicError {
    message: String,
}

impl PanicError {
    pub(crate) fn new(payload: Box<dyn std::any::Any + Send>) -> PanicError {
        let message = if let Some(text) = payload.downcast_ref::<&'static str>() {
            (*text).to_string()
        } else if let Some(text) = payload.downcast_ref::<String>() {
            text.clone()
        } else {
            "a value that is no text".to_string()
        };
        dispose(payload);
        PanicError { message }
    }

    /// What was passed to `panic!`, if it was a text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PanicError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "panic: {}", self.message)
    }
}

impl std::error::Error for PanicError {}

/// Why releasing what the component of a key had acquired failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum ReleaseFailure {
    /// The release function returned an error, or panicked (a [`PanicError`]).
    Failed(BoxError),
    /// The release is asynchronous and the locator was closed with
    /// [`Locator::close`](crate::Locator::close) or dropped: it did not run. Close such a
    /// locator with [`Locator::close_async`](crate::Locator::close_async).
    NeedsAsync,
}

/// Reports that releasing what the component of a key had acquired failed.
#[derive(Debug)]
pub struct ReleaseError {
    /// The key whose release failed.
    pub key: DIKey,
    /// Why.
    pub failure: ReleaseFailure,
}

impl fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.failure {
            ReleaseFailure::Failed(cause) => write!(f, "release of {}: {cause}", self.key),
            ReleaseFailure::NeedsAsync => write!(
                f,
                "release of {}: it is asynchronous and did not run: close the locator with close_async",
                self.key
            ),
        }
    }
}

impl std::error::Error for ReleaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            ReleaseFailure::Failed(cause) => Some(&**cause),
            ReleaseFailure::NeedsAsync => None,
        }
    }
}

/// The releases that failed when a locator was closed. Every release ran, whatever the others
/// returned.
#[derive(Debug)]
pub struct ReleaseErrors(pub Vec<ReleaseError>);

impl fmt::Display for ReleaseErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.0.iter().map(ReleaseError::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}

impl std::error::Error for ReleaseErrors {}

/// Why a plan could not be executed.
#[derive(Debug)]
#[non_exhaustive]
pub enum ProvisioningFailure {
    /// A constructor, a modification or the constructor of an element failed.
    Constructor {
        /// The key of the component that could not be made.
        key: DIKey,
        /// The binding whose constructor failed: the definition, a modification or an element.
        binding: Binding,
        /// The error of the constructor.
        cause: BoxError,
    },
    /// The plan has asynchronous steps and was given to a synchronous call. Nothing was run.
    Asynchronous {
        /// The keys whose constructors or releases are asynchronous.
        keys: Vec<DIKey>,
    },
    /// The plan takes a key from outside that the parent locator does not have. Nothing was
    /// run.
    MissingImport {
        /// The key.
        key: DIKey,
    },
    /// The parent locator was closed. Nothing was run.
    ParentClosed,
    /// The plan has a local dependency of a subcontext, which only a run of the subcontext
    /// gives. Nothing was run.
    LocalNotGiven {
        /// The key of the local dependency.
        key: DIKey,
    },
}

/// Reports that a plan could not be executed. Everything that had been acquired before the
/// failure has been released by the time the error is returned.
#[derive(Debug)]
pub struct ProvisioningError {
    /// What went wrong.
    pub failure: ProvisioningFailure,
    /// The releases that failed while what had been acquired was released.
    pub cleanup: Vec<ReleaseError>,
}

impl ProvisioningError {
    pub(crate) fn of(failure: ProvisioningFailure) -> ProvisioningError {
        ProvisioningError {
            failure,
            cleanup: Vec::new(),
        }
    }
}

impl fmt::Display for ProvisioningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.failure {
            ProvisioningFailure::Constructor {
                key,
                binding,
                cause,
            } => {
                write!(
                    f,
                    "cannot make {key} with {}: {cause}",
                    binding.describe_with_origin()
                )?;
            }
            ProvisioningFailure::Asynchronous { keys } => {
                let keys: Vec<String> = keys.iter().map(DIKey::to_string).collect();
                write!(
                    f,
                    "the plan needs to be awaited: making or releasing {} is asynchronous. Execute it with the asynchronous form of the call",
                    keys.join(", ")
                )?;
            }
            ProvisioningFailure::MissingImport { key } => {
                write!(
                    f,
                    "the plan imports {key}, which the parent locator does not have"
                )?;
            }
            ProvisioningFailure::ParentClosed => f.write_str("the parent locator is closed")?,
            ProvisioningFailure::LocalNotGiven { key } => {
                write!(
                    f,
                    "the plan needs the local dependency {key}, which only a run of its subcontext gives"
                )?;
            }
        }
        if !self.cleanup.is_empty() {
            let lines: Vec<String> = self.cleanup.iter().map(ReleaseError::to_string).collect();
            write!(
                f,
                "; releasing what had been acquired also failed: {}",
                lines.join("; ")
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ProvisioningError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            ProvisioningFailure::Constructor { cause, .. } => Some(&**cause),
            _ => None,
        }
    }
}

/// Why a locator has no component to give.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LookupError {
    /// The locator has no component for the key. A locator holds what its plan needed for its
    /// roots; a binding that no root reached made no component.
    NoInstance(DIKey),
    /// The component is gone: a parent of the locator, from which it would have come, was
    /// closed before the locator.
    Closed,
}

impl fmt::Display for LookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LookupError::NoInstance(key) => write!(f, "no component for the key {key}"),
            LookupError::Closed => f.write_str("a parent of the locator is closed"),
        }
    }
}

impl std::error::Error for LookupError {}

/// Why a run of a subcontext was refused before anything ran.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubcontextError {
    /// A value was given for a key that the subcontext does not declare as a local dependency.
    NotLocal {
        /// The key of the subcontext.
        subcontext: DIKey,
        /// The key that was given.
        key: DIKey,
    },
    /// A local dependency was given twice.
    GivenTwice {
        /// The key of the subcontext.
        subcontext: DIKey,
        /// The key that was given twice.
        key: DIKey,
    },
    /// A local dependency that the run needs was not given.
    NotGiven {
        /// The key of the subcontext.
        subcontext: DIKey,
        /// The key that is missing.
        key: DIKey,
    },
    /// The locator that holds the subcontext was closed or dropped.
    Closed {
        /// The key of the subcontext.
        subcontext: DIKey,
    },
    /// A run of the subcontext has asynchronous steps and was asked for with the synchronous
    /// `run`.
    Asynchronous {
        /// The key of the subcontext.
        subcontext: DIKey,
        /// The keys whose constructors or releases are asynchronous.
        keys: Vec<DIKey>,
    },
}

impl fmt::Display for SubcontextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SubcontextError::NotLocal { subcontext, key } => {
                write!(
                    f,
                    "{subcontext}: {key} is not declared as a local dependency"
                )
            }
            SubcontextError::GivenTwice { subcontext, key } => {
                write!(f, "{subcontext}: the local dependency {key} is given twice")
            }
            SubcontextError::NotGiven { subcontext, key } => {
                write!(f, "{subcontext}: the local dependency {key} is not given")
            }
            SubcontextError::Closed { subcontext } => {
                write!(
                    f,
                    "{subcontext}: the locator that holds the subcontext is closed"
                )
            }
            SubcontextError::Asynchronous { subcontext, keys } => {
                let keys: Vec<String> = keys.iter().map(DIKey::to_string).collect();
                write!(
                    f,
                    "{subcontext}: a run needs to be awaited: making or releasing {} is asynchronous. Use run_async",
                    keys.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for SubcontextError {}

/// Any error of the library.
///
/// The calls that can fail in one way only return the error of that way; the calls that go
/// through several phases, such as [`Injector::run`](crate::Injector::run), return this.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Mistakes in the definitions of a module.
    Definition(DefinitionErrors),
    /// No plan could be made.
    Planning(PlanningError),
    /// A plan could not be executed.
    Provisioning(ProvisioningError),
    /// Releases failed when a locator was closed.
    Release(ReleaseErrors),
    /// A locator had no component for a key.
    Lookup(LookupError),
    /// A run of a subcontext was refused.
    Subcontext(SubcontextError),
    /// A verification did not pass.
    Verification(Box<Report>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Definition(error) => error.fmt(f),
            Error::Planning(error) => error.fmt(f),
            Error::Provisioning(error) => error.fmt(f),
            Error::Release(error) => error.fmt(f),
            Error::Lookup(error) => error.fmt(f),
            Error::Subcontext(error) => error.fmt(f),
            Error::Verification(report) => report.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Provisioning(error) => error.source(),
            _ => None,
        }
    }
}

impl From<DefinitionErrors> for Error {
    fn from(error: DefinitionErrors) -> Error {
        Error::Definition(error)
    }
}

impl From<PlanningError> for Error {
    fn from(error: PlanningError) -> Error {
        Error::Planning(error)
    }
}

impl From<ProvisioningError> for Error {
    fn from(error: ProvisioningError) -> Error {
        Error::Provisioning(error)
    }
}

impl From<ReleaseErrors> for Error {
    fn from(error: ReleaseErrors) -> Error {
        Error::Release(error)
    }
}

impl From<LookupError> for Error {
    fn from(error: LookupError) -> Error {
        Error::Lookup(error)
    }
}

impl From<SubcontextError> for Error {
    fn from(error: SubcontextError) -> Error {
        Error::Subcontext(error)
    }
}
