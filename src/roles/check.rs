//! The wiring check: whether the roles can be assembled under every activation.

use std::collections::HashSet;

use crate::axis::{AxisInfo, Choice};
use crate::cli::RoleAppArgs;
use crate::error::DefinitionError;
use crate::planner::Roots;
use crate::produce::Injector;
use crate::verify::{Report, Verify};

use super::activation::parse_choice_words;
use super::app::{App, Parts, launcher_options};
use super::error::{ChoiceError, DeclarationError};
use super::info::{RoleBinding, RolesInfo, discover, role_list};
use super::logger::Logger;
use super::output::Output;
use super::signal::{Interrupt, ShutdownInitiator};

/// What [`App::check`] verifies. [`CheckConfig::new`] means every role under every activation.
///
/// ```
/// use drist::roles::CheckConfig;
///
/// let config = CheckConfig::new()
///     .roles("* -experimental")                     // all roles but one
///     .exclude_activations("repo:dummy world:real"); // a combination that is not supported
/// # let _ = config;
/// ```
#[derive(Clone, Debug, Default)]
pub struct CheckConfig {
    roles: String,
    exclude: String,
    verify: Verify,
}

impl CheckConfig {
    /// Every role, every activation, the default options of verification.
    pub fn new() -> CheckConfig {
        CheckConfig::default()
    }

    /// Selects the roles to check: `*` or nothing for all roles, `role1 role2` for these (with
    /// or without the colon), `* -role1 -role2` for all roles but these.
    pub fn roles(mut self, selection: impl Into<String>) -> CheckConfig {
        self.roles = selection.into();
        self
    }

    /// Names combinations of choices that the application does not support, which are not
    /// checked. Combinations are separated by `|`, the choices of one combination by spaces: a
    /// combination of several choices forbids them together, not each of them.
    ///
    /// ```text
    /// repo:dummy                           nothing with the dummy repository
    /// repo:dummy | scene:managed           nor anything with the managed scene
    /// repo:dummy mode:test | scene:managed the dummy repository only together with mode:test
    /// ```
    pub fn exclude_activations(mut self, combinations: impl Into<String>) -> CheckConfig {
        self.exclude = combinations.into();
        self
    }

    /// Further options of the verification, such as [`Verify::allow_unused`] or
    /// [`Verify::provided`]; the exclusions of the configuration are added to them.
    pub fn verify(mut self, options: Verify) -> CheckConfig {
        self.verify = options;
        self
    }
}

const ALL_ROLES: &str = "*";
const EXCLUDED: char = '-';
const ROLE_MARKER: char = ':';
const COMBINATION_SEPARATOR: char = '|';

fn invalid_selection(selection: &str) -> String {
    format!(
        "invalid role selection {selection:?}; the syntax is \"*\" for all roles, \"role1 role2\" for some, \"* -role1 -role2\" for all but some"
    )
}

/// Applies a role selection to the roles of the application.
fn select_roles(selection: &str, available: &[RoleBinding]) -> Result<Vec<RoleBinding>, String> {
    let mut tokens: Vec<&str> = selection.split_whitespace().collect();
    if tokens.is_empty() {
        tokens.push(ALL_ROLES);
    }
    let known: HashSet<&str> = available.iter().map(|r| r.descriptor.id()).collect();
    let mut named: HashSet<String> = HashSet::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut name = |id: &str| {
        if !known.contains(id) && !named.contains(id) {
            unknown.push(id.to_string());
        }
        named.insert(id.to_string());
    };
    let excluding = tokens[0] == ALL_ROLES;
    if excluding {
        for token in &tokens[1..] {
            match token.strip_prefix(EXCLUDED) {
                Some(id) if !id.is_empty() => name(id),
                _ => return Err(invalid_selection(selection)),
            }
        }
    } else {
        for token in &tokens {
            if token.starts_with(EXCLUDED) || *token == ALL_ROLES {
                return Err(invalid_selection(selection));
            }
            name(token.strip_prefix(ROLE_MARKER).unwrap_or(token));
        }
    }
    if !unknown.is_empty() {
        return Err(format!(
            "unknown roles in the selection {selection:?}: {}\n\n{}",
            unknown.join(", "),
            role_list(available)
        ));
    }
    let out: Vec<RoleBinding> = available
        .iter()
        .filter(|r| named.contains(r.descriptor.id()) != excluding)
        .cloned()
        .collect();
    if out.is_empty() {
        return Err(format!(
            "the selection {selection:?} leaves no role to check\n\n{}",
            role_list(available)
        ));
    }
    Ok(out)
}

/// Reads combinations of choices: `axis:choice axis:choice | axis:choice`.
fn parse_exclusions(text: &str, axes: &[AxisInfo]) -> Result<Vec<Vec<Choice>>, String> {
    let mut out = Vec::new();
    for part in text.split(COMBINATION_SEPARATOR) {
        let words: Vec<&str> = part.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let choices = parse_choice_words(words, axes).map_err(|error: ChoiceError| {
            format!("the excluded activation {:?}: {error}", part.trim())
        })?;
        out.push(choices);
    }
    Ok(out)
}

fn invalid(message: String) -> DefinitionError {
    DefinitionError {
        key: None,
        origin: None,
        message,
    }
}

impl App {
    /// Verifies, without constructing anything, that the roles of the application can be
    /// assembled under every activation: every combination of choices on its axes, except those
    /// that the configuration excludes. It is meant for a test:
    ///
    /// ```
    /// # use drist::module;
    /// # use drist::roles::{App, CheckConfig, bundled};
    /// # let app = App::new("shop", module![bundled()]);
    /// assert!(app.check(&CheckConfig::new()).ok());
    /// ```
    ///
    /// The selected roles are the roots of one verification, with what the launcher provides;
    /// the report is that of [`Injector::verify_with`]. The default activation and the required
    /// roles of the application play no part.
    ///
    /// A selection or an exclusion that cannot be understood, and mistakes in the declaration
    /// of roles or options, give a report that is not [`ok`](Report::ok) and whose `invalid`
    /// list says why.
    pub fn check(&self, config: &CheckConfig) -> Report {
        let refused = |errors: Vec<DefinitionError>| Report::refused(errors, &config.verify);
        let discovery = discover(&self.module);
        if !discovery.errors.is_empty() {
            return refused(
                discovery
                    .errors
                    .iter()
                    .map(|error: &DeclarationError| {
                        let place = error.place();
                        DefinitionError {
                            key: place.as_ref().map(|(key, _)| key.clone()),
                            origin: place.map(|(_, origin)| origin),
                            message: error.to_string(),
                        }
                    })
                    .collect(),
            );
        }
        let launcher = launcher_options();
        let options = self.merged_options(&launcher);
        if let Err(errors) = options.validate() {
            return refused(vec![invalid(
                DeclarationError::AppOptions(errors).to_string(),
            )]);
        }
        let selected = match select_roles(&config.roles, &discovery.available) {
            Ok(selected) => selected,
            Err(message) => return refused(vec![invalid(message)]),
        };
        let axes = self.module.axes();
        let exclusions = match parse_exclusions(&config.exclude, &axes) {
            Ok(exclusions) => exclusions,
            Err(message) => return refused(vec![invalid(message)]),
        };

        // what a launch would provide, with nothing in it
        let schema = self.schema(&options, &discovery.available, &axes);
        let module = self.launcher_module(
            Parts {
                args: RoleAppArgs::default(),
                info: RolesInfo {
                    available: discovery.available.clone(),
                    required: selected.clone(),
                },
                axes,
                logger: Logger::discard(),
                output: Output::new(std::io::sink(), false),
                shutdown: ShutdownInitiator::new(),
                interrupt: Interrupt::new(),
                schema,
            },
            &discovery,
        );
        let roots = Roots::keys_of(selected.into_iter().map(|r| r.key));
        let verify = exclusions
            .into_iter()
            .fold(config.verify.clone(), |verify, combination| {
                verify.exclude(combination)
            });
        Injector::new().verify_with(&module, roots, &verify)
    }
}
