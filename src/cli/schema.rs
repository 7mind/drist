use std::fmt;

/// The options that an application or a role accepts.
///
/// ```
/// use drist::cli::{ParserDef, parse};
///
/// let mut options = ParserDef::new();
/// let listen = options.arg("listen", "l", "address to listen on", "<host:port>");
/// let verbose = options.flag("verbose", "v", "log every request");
/// assert!(options.validate().is_ok());
///
/// let args = parse(&["-l", "localhost:8080", "-v"]).unwrap().global_parameters;
/// assert_eq!(args.find_value(&listen).map(|v| v.value.as_str()), Some("localhost:8080"));
/// assert!(args.has_flag(&verbose));
/// ```
///
/// A mistake in a declaration does not panic: the option is kept and [`ParserDef::validate`]
/// reports the mistake.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParserDef {
    args: Vec<ArgDef>,
    mistakes: Vec<DeclarationMistake>,
}

/// One declared option.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArgDef {
    /// The name of the option, without dashes; it matches whatever number of dashes the command
    /// line has.
    pub long: String,
    /// An optional second name, without dashes. An empty name counts as none.
    pub short: Option<String>,
    /// Describes the option in the help.
    pub doc: String,
    /// Tells an option with a value from a flag.
    pub takes_value: bool,
    /// Describes the value in the help, as in `<path>` or `{text|json}`.
    pub value_doc: String,
}

impl ArgDef {
    /// Tells whether a name from the command line is a name of the option.
    pub fn matches(&self, name: &str) -> bool {
        name == self.long || self.short_name() == Some(name)
    }

    /// The short name, if there is one that is not empty.
    pub(super) fn short_name(&self) -> Option<&str> {
        self.short.as_deref().filter(|s| !s.is_empty())
    }
}

/// Renders the names of the option as the help does: `-s, --long`, or `-s, -long` for a flag.
impl fmt::Display for ArgDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(short) = self.short_name() {
            write!(f, "-{short}, ")?;
        }
        let dashes = if self.takes_value { "--" } else { "-" };
        write!(f, "{dashes}{}", self.long)
    }
}

/// Which of the two names of an option a [`DeclarationMistake`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// The name that every option has.
    Long,
    /// The optional second name.
    Short,
}

impl fmt::Display for NameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NameKind::Long => "long",
            NameKind::Short => "short",
        })
    }
}

/// A mistake in the declaration of an option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarationMistake {
    /// The long name is empty.
    MissingName,
    /// A name starts with a dash.
    Dashes {
        /// Which name.
        kind: NameKind,
        /// The name as declared.
        name: String,
    },
    /// A name contains `=`, a space, a tab or a line feed.
    ForbiddenCharacter {
        /// Which name.
        kind: NameKind,
        /// The name as declared.
        name: String,
    },
    /// The short name equals the long name.
    SameShortAndLong {
        /// The name.
        name: String,
    },
    /// A name of the option is a name of an option declared before it.
    DeclaredTwice {
        /// The name.
        name: String,
    },
}

impl fmt::Display for DeclarationMistake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeclarationMistake::MissingName => f.write_str("an option needs a name"),
            DeclarationMistake::Dashes { kind, name } => write!(
                f,
                "the {kind} name {name:?} of an option must be given without dashes"
            ),
            DeclarationMistake::ForbiddenCharacter { kind, name } => write!(
                f,
                "the {kind} name {name:?} of an option must not contain '=' or a space"
            ),
            DeclarationMistake::SameShortAndLong { name } => {
                write!(f, "the option {name:?} has the same short and long name")
            }
            DeclarationMistake::DeclaredTwice { name } => {
                write!(f, "the option name {name:?} is declared twice")
            }
        }
    }
}

/// The mistakes in the declarations of a [`ParserDef`], in the order of the declarations.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeclarationErrors {
    /// Every mistake found; never empty when returned by [`ParserDef::validate`].
    pub mistakes: Vec<DeclarationMistake>,
}

impl fmt::Display for DeclarationErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        join_lines(f, &self.mistakes)
    }
}

impl std::error::Error for DeclarationErrors {}

/// Writes the items one per line, without a line feed after the last.
pub(super) fn join_lines<T: fmt::Display>(f: &mut fmt::Formatter<'_>, items: &[T]) -> fmt::Result {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            f.write_str("\n")?;
        }
        write!(f, "{item}")?;
    }
    Ok(())
}

/// The characters that a name of an option must not contain.
const FORBIDDEN_IN_NAMES: &[char] = &['=', ' ', '\t', '\n'];

fn check_name(kind: NameKind, name: &str) -> Option<DeclarationMistake> {
    if name.starts_with('-') {
        Some(DeclarationMistake::Dashes {
            kind,
            name: name.to_owned(),
        })
    } else if name.contains(FORBIDDEN_IN_NAMES) {
        Some(DeclarationMistake::ForbiddenCharacter {
            kind,
            name: name.to_owned(),
        })
    } else {
        None
    }
}

impl ParserDef {
    /// Returns a definition without options.
    pub fn new() -> ParserDef {
        ParserDef::default()
    }

    /// Declares an option that takes a value: `--name=value` or `-short value`. `short` is `""`
    /// for no short name; `value_doc` describes the value in the help.
    pub fn arg(&mut self, name: &str, short: &str, doc: &str, value_doc: &str) -> ArgDef {
        self.add(ArgDef {
            long: name.to_owned(),
            short: short_name(short),
            doc: doc.to_owned(),
            takes_value: true,
            value_doc: value_doc.to_owned(),
        })
    }

    /// Declares an option without a value: `-name` or `-short`. `short` is `""` for no short
    /// name.
    pub fn flag(&mut self, name: &str, short: &str, doc: &str) -> ArgDef {
        self.add(ArgDef {
            long: name.to_owned(),
            short: short_name(short),
            doc: doc.to_owned(),
            takes_value: false,
            value_doc: String::new(),
        })
    }

    fn add(&mut self, a: ArgDef) -> ArgDef {
        let short = a.short_name().unwrap_or("");
        if a.long.is_empty() {
            self.mistakes.push(DeclarationMistake::MissingName);
        }
        self.mistakes.extend(check_name(NameKind::Long, &a.long));
        self.mistakes.extend(check_name(NameKind::Short, short));
        if !short.is_empty() && short == a.long {
            self.mistakes.push(DeclarationMistake::SameShortAndLong {
                name: a.long.clone(),
            });
        }
        for other in &self.args {
            for name in [a.long.as_str(), short] {
                if !name.is_empty() && other.matches(name) {
                    self.mistakes.push(DeclarationMistake::DeclaredTwice {
                        name: name.to_owned(),
                    });
                }
            }
        }
        self.args.push(a.clone());
        a
    }

    /// Returns the declared options in the order of their declaration.
    pub fn enumerate(&self) -> &[ArgDef] {
        &self.args
    }

    /// Tells whether no option is declared.
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
    }

    /// Reports the mistakes in the declarations: a missing or malformed name, and a name that two
    /// options share.
    pub fn validate(&self) -> Result<(), DeclarationErrors> {
        if self.mistakes.is_empty() {
            Ok(())
        } else {
            Err(DeclarationErrors {
                mistakes: self.mistakes.clone(),
            })
        }
    }

    /// Returns the declared option with the given name.
    pub(super) fn find(&self, name: &str) -> Option<&ArgDef> {
        self.args.iter().find(|a| a.matches(name))
    }
}

fn short_name(short: &str) -> Option<String> {
    if short.is_empty() {
        None
    } else {
        Some(short.to_owned())
    }
}

/// The whole command line of an application, for the help.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParserSchema {
    /// The options of the application itself.
    pub global_args_schema: GlobalArgsSchema,
    /// The roles, in the order of the help.
    pub descriptors: Vec<RoleParserSchema>,
}

/// The options of the application itself. `doc` precedes the options in the help and `notes`
/// follow them; either may be empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GlobalArgsSchema {
    /// The declared options.
    pub parser: ParserDef,
    /// The text before the options.
    pub doc: String,
    /// The text after the options.
    pub notes: String,
}

/// The command line of one role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleParserSchema {
    /// The name of the role.
    pub id: String,
    /// The declared options.
    pub parser: ParserDef,
    /// The text before the options; may be empty.
    pub doc: String,
    /// The text after the options; may be empty.
    pub notes: String,
    /// Tells whether the role accepts free arguments.
    pub free_args_allowed: bool,
}
