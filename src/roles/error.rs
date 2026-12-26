//! The failures of a launch.

use std::fmt;

use crate::axis::AxisInfo;
use crate::binding::Origin;
use crate::cli::{DeclarationErrors, DuplicatedRoles, UsageError};
use crate::component::BoxError;
use crate::error::Error;
use crate::key::DIKey;

use super::info::format_axes;
use super::logger::{ParseFormatError, ParseLevelError};

/// Why a launch failed: every failure, in the order of the steps of the launch. The cause given
/// to [`ShutdownInitiator::fail`](super::ShutdownInitiator::fail) comes last, whenever it was
/// given.
///
/// It prints one failure per line.
#[derive(Debug)]
pub struct LaunchError {
    /// The failures; never empty when returned by the launcher.
    pub failures: Vec<LaunchFailure>,
}

impl LaunchError {
    pub(crate) fn of(failure: LaunchFailure) -> LaunchError {
        LaunchError {
            failures: vec![failure],
        }
    }
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, failure) in self.failures.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{failure}")?;
        }
        Ok(())
    }
}

impl std::error::Error for LaunchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.failures
            .first()
            .map(|f| f as &(dyn std::error::Error + 'static))
    }
}

/// One failure of a launch.
#[derive(Debug)]
#[non_exhaustive]
pub enum LaunchFailure {
    /// The command line was refused. Nothing was constructed.
    CommandLine {
        /// What is wrong.
        error: CommandLineError,
        /// The complete message for the user, with the roles or the format there are.
        message: String,
    },
    /// A role, or the options of the application, are declared wrongly. Nothing was
    /// constructed.
    Declaration(DeclarationError),
    /// The library failed: no plan could be made, a constructor failed, or a release failed.
    Library(Error),
    /// The [`Interrupt`](super::Interrupt) was requested before anything was constructed.
    InterruptedBeforeConstruction,
    /// The [`Interrupt`](super::Interrupt) was requested before a task could run; the task did
    /// not run.
    Interrupted {
        /// The task that did not run.
        role: String,
    },
    /// A task returned an error or panicked.
    TaskFailed {
        /// The task.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
    /// A service returned an error or panicked when it was started.
    ServiceStartFailed {
        /// The service.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
    /// The stop of a service returned an error or panicked.
    ServiceStopFailed {
        /// The service.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
    /// A component ended the application with
    /// [`ShutdownInitiator::fail`](super::ShutdownInitiator::fail).
    Shutdown {
        /// The cause it gave.
        cause: BoxError,
    },
    /// [`App::run`](super::App::run) refused a launch that needs
    /// [`App::run_async`](super::App::run_async). Nothing was constructed.
    NeedsAsync {
        /// The asynchronous roles that the launch names, or that a bundled role would run.
        roles: Vec<String>,
        /// The keys whose construction or release is asynchronous.
        keys: Vec<DIKey>,
    },
}

impl fmt::Display for LaunchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaunchFailure::CommandLine { message, .. } => f.write_str(message),
            LaunchFailure::Declaration(error) => error.fmt(f),
            LaunchFailure::Library(error) => error.fmt(f),
            LaunchFailure::InterruptedBeforeConstruction => {
                f.write_str("interrupted before anything was constructed")
            }
            LaunchFailure::Interrupted { role } => write!(f, "interrupted before the task :{role}"),
            LaunchFailure::TaskFailed { role, cause } => {
                write!(f, "the task :{role} failed: {cause}")
            }
            LaunchFailure::ServiceStartFailed { role, cause } => {
                write!(f, "the service :{role} failed to start: {cause}")
            }
            LaunchFailure::ServiceStopFailed { role, cause } => {
                write!(f, "the service :{role} failed to stop: {cause}")
            }
            LaunchFailure::Shutdown { cause } => {
                write!(f, "the application was shut down: {cause}")
            }
            LaunchFailure::NeedsAsync { roles, keys } => {
                f.write_str("the launch must be awaited: launch it with run_async")?;
                if !roles.is_empty() {
                    let roles: Vec<String> = roles.iter().map(|r| format!(":{r}")).collect();
                    write!(f, "; the roles {} are asynchronous", roles.join(", "))?;
                }
                if !keys.is_empty() {
                    let keys: Vec<String> = keys.iter().map(DIKey::to_string).collect();
                    write!(
                        f,
                        "; making or releasing {} is asynchronous",
                        keys.join(", ")
                    )?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for LaunchFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LaunchFailure::CommandLine { error, .. } => Some(error),
            LaunchFailure::Declaration(error) => Some(error),
            LaunchFailure::Library(error) => Some(error),
            LaunchFailure::TaskFailed { cause, .. }
            | LaunchFailure::ServiceStartFailed { cause, .. }
            | LaunchFailure::ServiceStopFailed { cause, .. }
            | LaunchFailure::Shutdown { cause } => Some(&**cause),
            _ => None,
        }
    }
}

/// What is wrong with a command line.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandLineError {
    /// A role is named more than once.
    DuplicatedRoles(DuplicatedRoles),
    /// Roles that the application does not have, in the order of the command line.
    UnknownRoles {
        /// Their names.
        roles: Vec<String>,
    },
    /// No role is named, and the application requires none.
    NoRoles,
    /// The arguments before the first role do not fit the options of the launcher and of the
    /// application.
    GlobalArguments(UsageError),
    /// The arguments of a role do not fit its descriptor.
    RoleArguments {
        /// The role.
        role: String,
        /// What does not fit.
        error: UsageError,
    },
    /// A choice of `-u` cannot be used.
    Choice(ChoiceError),
    /// The level of `-ll` is unknown.
    LogLevel(ParseLevelError),
    /// The format of `-lf` is unknown.
    LogFormat(ParseFormatError),
}

impl fmt::Display for CommandLineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandLineError::DuplicatedRoles(error) => error.fmt(f),
            CommandLineError::UnknownRoles { roles } => {
                write!(f, "unknown roles: {}", roles.join(", "))
            }
            CommandLineError::NoRoles => f.write_str(
                "no roles selected to launch, please select roles with the syntax `:roleName` on the command line",
            ),
            CommandLineError::GlobalArguments(error) => {
                write!(f, "the arguments before the first role: {error}")
            }
            CommandLineError::RoleArguments { role, error } => {
                write!(f, "the arguments of the role :{role}: {error}")
            }
            CommandLineError::Choice(error) => error.fmt(f),
            CommandLineError::LogLevel(error) => error.fmt(f),
            CommandLineError::LogFormat(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CommandLineError {}

/// Why choices written as `axis:choice` cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChoiceError {
    /// A word is not of the form `axis:choice`.
    Malformed {
        /// The word.
        text: String,
    },
    /// No axis of the application has the name.
    UnknownAxis {
        /// The name that was given.
        axis: String,
        /// The axes of the application.
        axes: Vec<AxisInfo>,
    },
    /// The axis has no such choice.
    UnknownChoice {
        /// The axis.
        axis: AxisInfo,
        /// The choice that was given.
        choice: String,
    },
    /// Different choices of one axis.
    Conflicting {
        /// Every axis with more than one choice, with its choices in the order given.
        conflicts: Vec<(AxisInfo, Vec<String>)>,
    },
}

impl fmt::Display for ChoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChoiceError::Malformed { text } => write!(
                f,
                "invalid axis choice {text:?}: the syntax is axisName:axisChoice, as in repo:prod"
            ),
            ChoiceError::UnknownAxis { axis, axes } if axes.is_empty() => {
                write!(f, "unknown axis {axis:?}: the application has no axes")
            }
            ChoiceError::UnknownAxis { axis, axes } => write!(
                f,
                "unknown axis {axis:?}; the application has {}",
                format_axes(axes)
            ),
            ChoiceError::UnknownChoice { axis, choice } => write!(
                f,
                "unknown choice {choice:?} of the axis {:?} (choices: {})",
                axis.name(),
                axis.choices().join(", ")
            ),
            ChoiceError::Conflicting { conflicts } => {
                let parts: Vec<String> = conflicts
                    .iter()
                    .map(|(axis, choices)| format!("{}: {}", axis.name(), choices.join(", ")))
                    .collect();
                write!(
                    f,
                    "conflicting choices, one choice can be activated on each axis: {}",
                    parts.join("; ")
                )
            }
        }
    }
}

impl std::error::Error for ChoiceError {}

/// A role, or the options of the application, declared wrongly.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeclarationError {
    /// The descriptor of a role has an empty name.
    EmptyRoleName {
        /// The key of the role.
        key: DIKey,
        /// Where the role was declared.
        origin: Origin,
    },
    /// The name of a role starts with a colon or contains a space.
    MalformedRoleName {
        /// The name.
        role: String,
        /// The key of the role.
        key: DIKey,
        /// Where the role was declared.
        origin: Origin,
    },
    /// The options of a role are declared wrongly.
    RoleOptions {
        /// The name of the role.
        role: String,
        /// The key of the role.
        key: DIKey,
        /// Where the role was declared.
        origin: Origin,
        /// The mistakes.
        errors: DeclarationErrors,
    },
    /// Two components are declared as roles of one name.
    RoleNameClash {
        /// The name.
        role: String,
        /// The key declared first, and where.
        first: (DIKey, Origin),
        /// The other key, and where.
        second: (DIKey, Origin),
    },
    /// Two declarations of one role, the same name and key bound under different conditions,
    /// disagree.
    RoleDeclarationsDisagree {
        /// The name.
        role: String,
        /// The key of both declarations.
        key: DIKey,
        /// Where the role was declared first.
        first: Origin,
        /// Where the declaration that disagrees with the first is.
        second: Origin,
        /// What differs, at least one.
        differences: Vec<RoleDifference>,
    },
    /// The options of the application, together with those of the launcher, are declared
    /// wrongly.
    AppOptions(DeclarationErrors),
}

/// What two declarations of one role may disagree in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RoleDifference {
    /// The descriptor: its documentation, its notes, its options or whether it takes free
    /// arguments.
    Descriptor,
    /// Whether the role is a task or a service.
    Kind,
    /// Whether the role is asynchronous.
    Async,
}

impl fmt::Display for RoleDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RoleDifference::Descriptor => "the descriptor",
            RoleDifference::Kind => "the kind",
            RoleDifference::Async => "whether it is asynchronous",
        })
    }
}

impl DeclarationError {
    /// The key and the position of the role concerned, if it concerns one.
    pub(crate) fn place(&self) -> Option<(DIKey, Origin)> {
        match self {
            DeclarationError::EmptyRoleName { key, origin }
            | DeclarationError::MalformedRoleName { key, origin, .. }
            | DeclarationError::RoleOptions { key, origin, .. } => Some((key.clone(), *origin)),
            DeclarationError::RoleNameClash { second, .. } => Some(second.clone()),
            DeclarationError::RoleDeclarationsDisagree { key, second, .. } => {
                Some((key.clone(), *second))
            }
            DeclarationError::AppOptions(_) => None,
        }
    }
}

impl fmt::Display for DeclarationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeclarationError::EmptyRoleName { key, origin } => write!(
                f,
                "the role {key} declared at {origin}: a role needs a name: the id of its descriptor is empty"
            ),
            DeclarationError::MalformedRoleName { role, key, origin } => write!(
                f,
                "the role {key} declared at {origin}: the role name {role:?} must not start with a colon or contain a space"
            ),
            DeclarationError::RoleOptions {
                role,
                key,
                origin,
                errors,
            } => write!(
                f,
                "the role {key} declared at {origin}: the options of the role {role:?}: {errors}"
            ),
            DeclarationError::RoleNameClash {
                role,
                first,
                second,
            } => write!(
                f,
                "role name clash: {role:?} is declared by {} at {} and by {} at {}; every role needs a name of its own",
                first.0, first.1, second.0, second.1
            ),
            DeclarationError::RoleDeclarationsDisagree {
                role,
                key,
                first,
                second,
                differences,
            } => {
                let differences: Vec<String> =
                    differences.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "the role {role:?} ({key}) is declared at {first} and at {second} with different {}; every declaration of a role must agree in its descriptor, its kind and whether it is asynchronous",
                    differences.join(", ")
                )
            }
            DeclarationError::AppOptions(errors) => write!(
                f,
                "the options of the application are declared wrongly: {errors}"
            ),
        }
    }
}

impl std::error::Error for DeclarationError {}

/// What the roles that `:all-tasks` or `:all-roles` ran reported: the error of these bundled
/// roles.
#[derive(Debug)]
pub struct RunAllError {
    /// The failures, in the order in which they happened.
    pub failures: Vec<RunAllFailure>,
}

impl fmt::Display for RunAllError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.failures.iter().map(ToString::to_string).collect();
        f.write_str(&lines.join("; "))
    }
}

impl std::error::Error for RunAllError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.failures.first().map(|failure| match failure {
            RunAllFailure::TaskFailed { cause, .. }
            | RunAllFailure::ServiceStartFailed { cause, .. }
            | RunAllFailure::ServiceStopFailed { cause, .. } => {
                &**cause as &(dyn std::error::Error + 'static)
            }
        })
    }
}

/// One failure of a role that `:all-tasks` or `:all-roles` ran.
#[derive(Debug)]
#[non_exhaustive]
pub enum RunAllFailure {
    /// A task returned an error or panicked; the tasks after it did not run.
    TaskFailed {
        /// The task.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
    /// A service failed to start; the services after it did not start and those before it were
    /// stopped.
    ServiceStartFailed {
        /// The service.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
    /// The stop of a service failed.
    ServiceStopFailed {
        /// The service.
        role: String,
        /// Its error, or a [`PanicError`](crate::PanicError).
        cause: BoxError,
    },
}

impl fmt::Display for RunAllFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunAllFailure::TaskFailed { role, cause } => write!(f, "task :{role}: {cause}"),
            RunAllFailure::ServiceStartFailed { role, cause } => {
                write!(f, "service :{role} failed to start: {cause}")
            }
            RunAllFailure::ServiceStopFailed { role, cause } => {
                write!(f, "service :{role} failed to stop: {cause}")
            }
        }
    }
}
