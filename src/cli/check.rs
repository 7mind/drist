use std::fmt;

use super::args::EntrypointArgs;
use super::schema::{ArgDef, ParserDef, join_lines};

/// One way in which parsed arguments do not fit the declared options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageProblem {
    /// No option of this name is declared.
    UnknownOption {
        /// The name from the command line.
        name: String,
    },
    /// An option that needs a value was given as a flag.
    MissingValue {
        /// The declared option.
        option: ArgDef,
    },
    /// A flag was given a value.
    UnexpectedValue {
        /// The declared flag.
        option: ArgDef,
        /// The value it was given.
        value: String,
    },
    /// Free arguments were given where none are accepted.
    UnexpectedArguments {
        /// The free arguments, in order.
        args: Vec<String>,
    },
}

impl fmt::Display for UsageProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UsageProblem::UnknownOption { name } => write!(f, "unknown option {name:?}"),
            UsageProblem::MissingValue { option } => {
                write!(f, "the option {option} needs a value")
            }
            UsageProblem::UnexpectedValue { option, value } => write!(
                f,
                "the flag {option} takes no value, but was given {value:?}; write free arguments after \"--\""
            ),
            UsageProblem::UnexpectedArguments { args } => {
                write!(f, "unexpected arguments: {}", args.join(" "))
            }
        }
    }
}

/// The refusal of arguments that a [`ParserDef`] does not allow.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageError {
    /// The findings: about flags, then about values, then about free arguments. Never empty when
    /// returned by [`ParserDef::check`].
    pub problems: Vec<UsageProblem>,
}

/// Writes the problems one per line.
impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        join_lines(f, &self.problems)
    }
}

impl std::error::Error for UsageError {}

impl ParserDef {
    /// Compares parsed arguments with the declared options. It reports options that are not
    /// declared, an option that needs a value and has none, a flag that was given a value, and
    /// free arguments where none are accepted.
    ///
    /// [`parse`](super::parse) cannot know that an option is a flag: `-verbose input.txt` reads
    /// as the option `verbose` with the value `input.txt`. `check` reports that as a flag that was
    /// given a value; a free argument after a flag is written after `--`.
    pub fn check(&self, args: &EntrypointArgs, free_args_allowed: bool) -> Result<(), UsageError> {
        let mut problems = Vec::new();
        for flag in &args.flags {
            match self.find(&flag.name) {
                None => problems.push(UsageProblem::UnknownOption {
                    name: flag.name.clone(),
                }),
                Some(def) if def.takes_value => problems.push(UsageProblem::MissingValue {
                    option: def.clone(),
                }),
                Some(_) => {}
            }
        }
        for value in &args.values {
            match self.find(&value.name) {
                None => problems.push(UsageProblem::UnknownOption {
                    name: value.name.clone(),
                }),
                Some(def) if !def.takes_value => problems.push(UsageProblem::UnexpectedValue {
                    option: def.clone(),
                    value: value.value.clone(),
                }),
                Some(_) => {}
            }
        }
        if !args.free_args.is_empty() && !free_args_allowed {
            problems.push(UsageProblem::UnexpectedArguments {
                args: args.free_args.clone(),
            });
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(UsageError { problems })
        }
    }
}
