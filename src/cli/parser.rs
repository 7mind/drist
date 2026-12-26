use std::collections::BTreeMap;
use std::fmt;

use super::args::{EntrypointArgs, RawFlag, RawValue, RoleAppArgs, RoleArgs};

/// The refusal of a command line that names a role more than once. The parsed arguments come
/// with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DuplicatedRoles {
    /// The names of the roles in question, sorted by their bytes, each once.
    pub roles: Vec<String>,
    /// The command line as [`parse`] read it, every role included.
    pub parsed: RoleAppArgs,
}

impl fmt::Display for DuplicatedRoles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "duplicated roles: {}", self.roles.join(", "))
    }
}

impl std::error::Error for DuplicatedRoles {}

/// Describes the format of a command line, for messages about a malformed one.
pub const EXAMPLE: &str = r#"General commandline format:

  [OPTION...] [ROLE...]

    OPTION is one of the following:

      --flag-name
      --value-name=value
      -flag
      -shortname value

    ROLE is :role-name [OPTION...] [--] [<role-argument>...]

Example:

  -with-flag --option=value :my-role
  -with-flag --option=value :my-role --role-config=myconfig.json :other-role
  -with-flag --option=value :first-role --role-config=myconfig.json -- --role-option=value role args here \
    :convert -- input.txt output.jpg

Try ':help' to get application specific help"#;

const ROLE_MARKER: char = ':';
const SEPARATOR: &str = "--";
const LONG_PREFIX: &str = "--";
const SHORT_PREFIX: &str = "-";
const VALUE_DELIMITER: char = '=';

/// Splits a command line (without the program name) into the arguments of the application and of
/// each role. The only refusal is a command line that names a role twice; the parsed arguments
/// come with it.
///
/// Every argument ends up in exactly one section: the `raw` arguments of the application, then
/// for each role its name with a colon in front and its `raw` arguments, give back the input.
#[allow(
    clippy::result_large_err,
    reason = "the refusal carries the parsed command line; a command line is parsed once"
)]
pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<RoleAppArgs, DuplicatedRoles> {
    let (primary, modalities) = split_modalities(args);
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, _) in &modalities {
        *count.entry(id).or_insert(0) += 1;
    }
    let bad: Vec<String> = count
        .into_iter()
        .filter(|&(_, n)| n > 1)
        .map(|(id, _)| id.to_owned())
        .collect();
    let parsed = RoleAppArgs {
        global_parameters: parse_sub_args(primary),
        roles: modalities
            .into_iter()
            .map(|(id, args)| RoleArgs {
                role: id.to_owned(),
                role_parameters: parse_sub_args(args),
            })
            .collect(),
    };
    if bad.is_empty() {
        Ok(parsed)
    } else {
        Err(DuplicatedRoles { roles: bad, parsed })
    }
}

/// Recognises the argument that starts a role and returns the name of the role.
fn role_id(arg: &str) -> Option<&str> {
    match arg.strip_prefix(ROLE_MARKER) {
        Some(id) if !id.is_empty() => Some(id),
        _ => None,
    }
}

type Modality<'a> = (&'a str, Vec<&'a str>);

/// Cuts the command line at the arguments that start a role.
fn split_modalities<S: AsRef<str>>(args: &[S]) -> (Vec<&str>, Vec<Modality<'_>>) {
    let mut primary = Vec::new();
    let mut modalities: Vec<Modality<'_>> = Vec::new();
    for arg in args {
        let arg = arg.as_ref();
        if let Some(id) = role_id(arg) {
            modalities.push((id, Vec::new()));
        } else if let Some((_, role_args)) = modalities.last_mut() {
            role_args.push(arg);
        } else {
            primary.push(arg);
        }
    }
    (primary, modalities)
}

enum ArgKind<'a> {
    Free(&'a str),
    Flag(&'a str),
    Value(&'a str, &'a str),
    Separator,
}

/// Tells what one argument is by its shape alone.
fn classify(arg: &str) -> ArgKind<'_> {
    if arg == SEPARATOR {
        return ArgKind::Separator;
    }
    if let Some(name) = arg.strip_prefix(LONG_PREFIX) {
        return match name.split_once(VALUE_DELIMITER) {
            Some((name, value)) => ArgKind::Value(name, value),
            None => ArgKind::Flag(name),
        };
    }
    match arg.strip_prefix(SHORT_PREFIX) {
        Some(name) => ArgKind::Flag(name),
        None => ArgKind::Free(arg),
    }
}

/// Parses the arguments of the application or of one role.
fn parse_sub_args(args: Vec<&str>) -> EntrypointArgs {
    let mut out = EntrypointArgs {
        raw: args.iter().map(|&a| a.to_owned()).collect(),
        ..EntrypointArgs::default()
    };
    // a flag that the next argument may turn into a value
    let mut open: Option<&str> = None;
    let mut rest = args.iter();
    for &arg in rest.by_ref() {
        match classify(arg) {
            ArgKind::Free(value) => match open.take() {
                Some(name) => out.values.push(RawValue {
                    name: name.to_owned(),
                    value: value.to_owned(),
                }),
                None => out.free_args.push(value.to_owned()),
            },
            ArgKind::Value(name, value) => {
                close_flag(&mut out, open.take());
                out.values.push(RawValue {
                    name: name.to_owned(),
                    value: value.to_owned(),
                });
            }
            ArgKind::Flag(name) => {
                close_flag(&mut out, open.take());
                open = Some(name);
            }
            ArgKind::Separator => {
                close_flag(&mut out, open.take());
                break;
            }
        }
    }
    close_flag(&mut out, open);
    out.free_args.extend(rest.map(|&a| a.to_owned()));
    out
}

fn close_flag(out: &mut EntrypointArgs, open: Option<&str>) {
    if let Some(name) = open {
        out.flags.push(RawFlag {
            name: name.to_owned(),
        });
    }
}
