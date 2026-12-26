//! The defects of a dependency graph, as planning and verification report them.

use std::fmt;

use crate::axis::Activation;
use crate::binding::Binding;
use crate::key::DIKey;

/// Classifies what is wrong with a dependency graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IssueKind {
    /// A component is needed and no binding of its key applies.
    MissingBinding,
    /// Several bindings of a key apply and none of them is more specific than all the others,
    /// or the activation leaves open the axis that would decide between them.
    ConflictingBindings,
    /// A set element or a modification is conditional on an axis for which the activation has
    /// no choice, so it is not known whether it takes part.
    UnsetAxis,
    /// Modifications apply to a key that no binding makes.
    ModificationWithoutBinding,
    /// Components depend on each other in a circle.
    DependencyCycle,
}

impl fmt::Display for IssueKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            IssueKind::MissingBinding => "missing binding",
            IssueKind::ConflictingBindings => "conflicting bindings",
            IssueKind::UnsetAxis => "condition on an unset axis",
            IssueKind::ModificationWithoutBinding => "modification without a binding",
            IssueKind::DependencyCycle => "dependency cycle",
        })
    }
}

/// One defect of a dependency graph, found by planning or by verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// What is wrong.
    pub kind: IssueKind,
    /// The key at fault.
    pub key: DIKey,
    /// The way from a root to the key: every key depends on the next.
    pub path: Vec<DIKey>,
    /// The bindings concerned: the candidates in conflict, the element or the modification on
    /// an unset axis, the modifications without a binding, the bindings that form a cycle, or,
    /// for a missing binding, the bindings that need the key.
    pub bindings: Vec<Binding>,
    /// The name of the unset axis of an [`IssueKind::UnsetAxis`] issue.
    pub axis: Option<&'static str>,
    /// The keys of a [`IssueKind::DependencyCycle`]: every key depends on the next and the last
    /// on the first.
    pub cycle: Vec<DIKey>,
}

pub(crate) fn keys_string(keys: &[DIKey], separator: &str) -> String {
    let parts: Vec<String> = keys.iter().map(DIKey::to_string).collect();
    parts.join(separator)
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.key)?;
        if self.path.len() > 1 {
            write!(f, "\n    path: {}", keys_string(&self.path, " -> "))?;
        }
        let label = match self.kind {
            IssueKind::MissingBinding => "needed by",
            IssueKind::ConflictingBindings => "candidates",
            IssueKind::UnsetAxis => {
                write!(
                    f,
                    "\n    axis without a choice: {}",
                    self.axis.unwrap_or("?")
                )?;
                "conditional"
            }
            IssueKind::ModificationWithoutBinding => "modifications",
            IssueKind::DependencyCycle => {
                if let Some(first) = self.cycle.first() {
                    write!(
                        f,
                        "\n    cycle: {} -> {first}",
                        keys_string(&self.cycle, " -> ")
                    )?;
                }
                "bindings"
            }
        };
        if !self.bindings.is_empty() {
            write!(f, "\n    {label}:")?;
            for binding in &self.bindings {
                write!(f, "\n        {binding}")?;
            }
        }
        Ok(())
    }
}

/// Why no plan could be made for a module under an activation: every defect that planning
/// found, not the first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanningError {
    /// The activation that was planned under.
    pub activation: Activation,
    /// The roots that were planned for.
    pub roots: Vec<DIKey>,
    /// The defects.
    pub issues: Vec<Issue>,
}

impl fmt::Display for PlanningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let noun = if self.issues.len() == 1 {
            "issue"
        } else {
            "issues"
        };
        write!(
            f,
            "planning failed under the activation {}: {} {noun}",
            self.activation,
            self.issues.len()
        )?;
        for issue in &self.issues {
            write!(f, "\n\n{issue}")?;
        }
        Ok(())
    }
}

impl std::error::Error for PlanningError {}
