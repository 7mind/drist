//! What the launcher tells the application about itself, and how it finds the roles of a
//! module.

use std::collections::HashMap;
use std::fmt;

use crate::axis::AxisInfo;
use crate::binding::{Binding, Origin};
use crate::key::DIKey;
use crate::module::Module;

use super::error::{DeclarationError, RoleDifference};
use super::role::{Descriptor, RoleKind, RoleTag};

/// A role that a module declares.
///
/// It prints as `api, service ApiServer, defined at src/main.rs:42`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleBinding {
    /// The name and the command line of the role.
    pub descriptor: Descriptor,
    /// Whether it is a task or a service.
    pub kind: RoleKind,
    /// Whether it was declared with [`make_async_task`](super::make_async_task) or
    /// [`make_async_service`](super::make_async_service), so that only
    /// [`App::run_async`](super::App::run_async) launches it.
    pub is_async: bool,
    /// The key of the component that is the role.
    pub key: DIKey,
    /// Where the role was declared; with several conditional bindings, the first.
    pub origin: Origin,
    /// Whether it is one of the roles of [`bundled`](super::bundled).
    pub bundled: bool,
}

impl fmt::Display for RoleBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}, {} {}, defined at {}",
            self.descriptor.id(),
            self.kind,
            self.key,
            self.origin
        )
    }
}

/// Which roles the application has and which of them this launch runs. The launcher makes it
/// available as a component.
///
/// It prints the available roles, one per line, with `[+]` in front of those that run and
/// `[ ]` in front of the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RolesInfo {
    /// All roles of the application, sorted by name.
    pub available: Vec<RoleBinding>,
    /// The roles of this launch, in the order in which they were asked for.
    pub required: Vec<RoleBinding>,
}

impl RolesInfo {
    pub(crate) fn find(&self, id: &str) -> Option<&RoleBinding> {
        self.available.iter().find(|r| r.descriptor.id() == id)
    }
}

impl fmt::Display for RolesInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, role) in self.available.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            let runs = self
                .required
                .iter()
                .any(|r| r.descriptor.id() == role.descriptor.id());
            write!(f, "{} {role}", if runs { "[+]" } else { "[ ]" })?;
        }
        Ok(())
    }
}

/// The axes of the application with their choices. The launcher makes it available as a
/// component.
///
/// It prints as `repo:(prod|dummy) world:(real|mock)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivationInfo {
    /// The axes, in the order of their first occurrence in the module.
    pub axes: Vec<AxisInfo>,
}

impl fmt::Display for ActivationInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_axes(&self.axes))
    }
}

/// Renders axes as `repo:(prod|dummy) world:(real|mock)`.
pub(crate) fn format_axes(axes: &[AxisInfo]) -> String {
    let parts: Vec<String> = axes
        .iter()
        .map(|a| format!("{}:({})", a.name(), a.choices().join("|")))
        .collect();
    parts.join(" ")
}

/// The name and the version of the running application. The launcher makes it available as a
/// component.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppInfo {
    /// The name given to [`App::new`](super::App::new).
    pub name: String,
    /// The version given to [`App::version`](super::App::version); empty when none was.
    pub version: String,
}

/// One binding of a role. A role has several when it is bound under several conditions.
pub(crate) struct Variant {
    pub role: String,
    pub binding: Binding,
    pub tag: RoleTag,
}

/// The roles that a module declares.
pub(crate) struct Discovery {
    /// Sorted by name.
    pub available: Vec<RoleBinding>,
    /// Every binding of a role, in the order of the module.
    pub variants: Vec<Variant>,
    /// The annotation of the first binding of every role.
    pub tags: HashMap<String, RoleTag>,
    pub errors: Vec<DeclarationError>,
}

impl Discovery {
    pub fn tag(&self, id: &str) -> &RoleTag {
        self.tags
            .get(id)
            .expect("invariant: every available role has the annotation of its first binding")
    }
}

const FORBIDDEN_IN_ROLE_NAMES: &[char] = &[' ', '\t', '\n'];
const ROLE_MARKER: char = ':';

fn check_descriptor(tag: &RoleTag, binding: &Binding) -> Vec<DeclarationError> {
    let descriptor = &tag.descriptor;
    let (key, origin) = (binding.key().clone(), binding.origin());
    let mut errors = Vec::new();
    let id = descriptor.id();
    if id.is_empty() {
        errors.push(DeclarationError::EmptyRoleName {
            key: key.clone(),
            origin,
        });
    } else if id.starts_with(ROLE_MARKER) || id.contains(FORBIDDEN_IN_ROLE_NAMES) {
        errors.push(DeclarationError::MalformedRoleName {
            role: id.to_string(),
            key: key.clone(),
            origin,
        });
    }
    if let Err(mistakes) = descriptor.option_defs().validate() {
        errors.push(DeclarationError::RoleOptions {
            role: id.to_string(),
            key,
            origin,
            errors: mistakes,
        });
    }
    errors
}

/// What a further declaration of a role changes from the first.
fn differences(first: &RoleBinding, tag: &RoleTag) -> Vec<RoleDifference> {
    let mut out = Vec::new();
    if first.descriptor != tag.descriptor {
        out.push(RoleDifference::Descriptor);
    }
    if first.kind != tag.runner.kind() {
        out.push(RoleDifference::Kind);
    }
    if first.is_async != tag.is_async {
        out.push(RoleDifference::Async);
    }
    out
}

/// Lists the roles that the bindings of a module declare.
pub(crate) fn discover(module: &Module) -> Discovery {
    let mut first: HashMap<String, RoleBinding> = HashMap::new();
    let mut tags: HashMap<String, RoleTag> = HashMap::new();
    let mut variants = Vec::new();
    let mut errors = Vec::new();
    for binding in module.bindings() {
        let Some(tag) = binding.annotation::<RoleTag>() else {
            continue;
        };
        let faults = check_descriptor(tag, binding);
        if !faults.is_empty() {
            errors.extend(faults);
            continue;
        }
        let id = tag.descriptor.id().to_string();
        match first.get(&id) {
            None => {
                first.insert(
                    id.clone(),
                    RoleBinding {
                        descriptor: tag.descriptor.clone(),
                        kind: tag.runner.kind(),
                        is_async: tag.is_async,
                        key: binding.key().clone(),
                        origin: binding.origin(),
                        bundled: tag.bundled,
                    },
                );
                tags.insert(id.clone(), tag.clone());
            }
            Some(role) if role.key != *binding.key() => {
                // two components under one name would both be launched by it, or one of them
                // silently not at all
                errors.push(DeclarationError::RoleNameClash {
                    role: id,
                    first: (role.key.clone(), role.origin),
                    second: (binding.key().clone(), binding.origin()),
                });
                continue;
            }
            Some(role) => {
                let differences = differences(role, tag);
                if !differences.is_empty() {
                    // the runner, and whether the role is asynchronous, must not depend on the
                    // activation
                    errors.push(DeclarationError::RoleDeclarationsDisagree {
                        role: id,
                        key: role.key.clone(),
                        first: role.origin,
                        second: binding.origin(),
                        differences,
                    });
                    continue;
                }
            }
        }
        variants.push(Variant {
            role: id,
            binding: binding.clone(),
            tag: tag.clone(),
        });
    }
    let mut available: Vec<RoleBinding> = first.into_values().collect();
    available.sort_by(|a, b| a.descriptor.id().cmp(b.descriptor.id()));
    Discovery {
        available,
        variants,
        tags,
        errors,
    }
}

/// The list of roles that a refusal shows.
pub(crate) fn role_list(available: &[RoleBinding]) -> String {
    if available.is_empty() {
        return "the application declares no roles".to_string();
    }
    let info = RolesInfo {
        available: available.to_vec(),
        required: Vec::new(),
    };
    format!("Available roles:\n{info}")
}
