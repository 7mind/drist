//! Plans: which bindings make the roots, and in which order.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::axis::{Activation, choices_string};
use crate::binding::Binding;
use crate::issue::keys_string;
use crate::key::DIKey;

/// What a step of a plan does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StepKind {
    /// Runs the constructor of the selected binding and then the modifications.
    Make,
    /// Runs the constructors of the elements and collects their results into a set.
    Set,
    /// Takes the component from outside the plan: from the parent locator, or, in the plan of a
    /// subcontext, from the locator that holds the subcontext.
    Import,
    /// Stands for a local dependency of a subcontext: the caller of a run supplies it.
    Local,
}

impl fmt::Display for StepKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            StepKind::Make => "make",
            StepKind::Set => "set",
            StepKind::Import => "import",
            StepKind::Local => "local",
        })
    }
}

/// One operation of a [`Plan`]: it makes the component of one key.
#[derive(Clone)]
pub struct Step {
    pub(crate) key: DIKey,
    pub(crate) kind: StepKind,
    pub(crate) dependencies: Vec<DIKey>,
    pub(crate) binding: Option<Binding>,
    pub(crate) modifications: Vec<Binding>,
    pub(crate) declaration: Option<Binding>,
    pub(crate) elements: Vec<Binding>,
    pub(crate) subplan: Option<Plan>,
}

impl Step {
    /// The key whose component the step makes.
    pub fn key(&self) -> &DIKey {
        &self.key
    }

    /// What the step does.
    pub fn kind(&self) -> StepKind {
        self.kind
    }

    /// The keys the step needs. Their steps come earlier in the plan. For the step of a
    /// subcontext they are what its runs take from this plan.
    pub fn dependencies(&self) -> &[DIKey] {
        &self.dependencies
    }

    /// The binding that makes the component; [`StepKind::Make`] only.
    pub fn binding(&self) -> Option<&Binding> {
        self.binding.as_ref()
    }

    /// The modifications, in the order in which they are applied; [`StepKind::Make`] only.
    pub fn modifications(&self) -> &[Binding] {
        &self.modifications
    }

    /// The bindings of the elements of the set, in the order of the set; [`StepKind::Set`]
    /// only.
    pub fn elements(&self) -> &[Binding] {
        &self.elements
    }

    /// The plan of one run of the subcontext that the step makes; `None` for other steps. Its
    /// roots are what a run needs in the end; its [`StepKind::Import`] steps are taken from
    /// this plan and its [`StepKind::Local`] steps from the caller of the run.
    pub fn subplan(&self) -> Option<&Plan> {
        self.subplan.as_ref()
    }

    /// The bindings whose constructors the step runs, in order.
    pub(crate) fn bindings(&self) -> impl Iterator<Item = &Binding> {
        self.binding
            .iter()
            .chain(&self.modifications)
            .chain(&self.elements)
    }
}

/// The decision how to construct the roots of a module under an activation: which binding makes
/// every component that is needed, and in which order.
///
/// A plan is an immutable value that is cheap to clone, independent of the injector that made
/// it. It can be inspected, printed and executed any number of times; every execution creates
/// its own components.
#[derive(Clone)]
pub struct Plan {
    data: Arc<PlanData>,
}

struct PlanData {
    activation: Activation,
    roots: Vec<DIKey>,
    steps: Vec<Step>,
    index: HashMap<DIKey, usize>,
    undetermined: Vec<Binding>,
}

impl Plan {
    pub(crate) fn new(
        activation: Activation,
        roots: Vec<DIKey>,
        steps: Vec<Step>,
        undetermined: Vec<Binding>,
    ) -> Plan {
        let index = steps
            .iter()
            .enumerate()
            .map(|(i, s)| (s.key.clone(), i))
            .collect();
        Plan {
            data: Arc::new(PlanData {
                activation,
                roots,
                steps,
                index,
                undetermined,
            }),
        }
    }

    /// The activation the plan was made under.
    pub fn activation(&self) -> &Activation {
        &self.data.activation
    }

    /// The keys the plan was made for.
    pub fn roots(&self) -> &[DIKey] {
        &self.data.roots
    }

    /// The operations of the plan in the order of their execution: every step comes after the
    /// steps it depends on, and among the steps that could come next, the one whose binding the
    /// module defines first is taken.
    pub fn steps(&self) -> &[Step] {
        &self.data.steps
    }

    /// The operation that makes the component of a key, if the plan has one.
    pub fn step(&self, key: &DIKey) -> Option<&Step> {
        self.data.index.get(key).map(|&i| &self.data.steps[i])
    }

    /// The keys the plan takes from outside.
    pub fn imports(&self) -> Vec<DIKey> {
        self.of_kind(StepKind::Import)
    }

    pub(crate) fn of_kind(&self, kind: StepKind) -> Vec<DIKey> {
        self.data
            .steps
            .iter()
            .filter(|s| s.kind == kind)
            .map(|s| s.key.clone())
            .collect()
    }

    /// The bindings that were selected as the only candidates of their keys while one of their
    /// axes had no choice, in this plan and in the plans of its subcontexts. A choice on that
    /// axis can remove such a binding from the plan; it never replaces it by another. A plan
    /// without such bindings is the plan of every activation that completes this one, with the
    /// same plans of its subcontexts.
    pub fn undetermined(&self) -> &[Binding] {
        &self.data.undetermined
    }

    /// Whether executing the plan, or releasing what it made, has to be awaited: one of its
    /// steps has an asynchronous constructor or an asynchronous release.
    ///
    /// Such a plan is executed with [`Injector::produce_async`](crate::Injector::produce_async).
    /// The plans of subcontexts do not count: a run of a subcontext is asked for on its own,
    /// and [`Subcontext::is_async`](crate::Subcontext::is_async) tells whether it has to be
    /// awaited.
    pub fn is_async(&self) -> bool {
        !self.async_steps().is_empty()
    }

    /// The keys whose steps make this plan asynchronous. The steps of the plans of subcontexts
    /// do not count: a run of a subcontext is asked for on its own.
    pub(crate) fn async_steps(&self) -> Vec<DIKey> {
        self.data
            .steps
            .iter()
            .filter(|s| s.bindings().any(Binding::is_async))
            .map(|s| s.key.clone())
            .collect()
    }

    fn render(&self, out: &mut String, indent: &str) {
        for step in &self.data.steps {
            match step.kind {
                StepKind::Import | StepKind::Local => {
                    out.push_str(&format!("\n{indent}{} {}", step.kind, step.key));
                }
                StepKind::Set => {
                    out.push_str(&format!("\n{indent}set {}", step.key));
                    for element in &step.elements {
                        out.push_str(&format!("\n{indent}  + {}", body(element)));
                    }
                }
                StepKind::Make => {
                    let made_by = step.binding.as_ref().map(body).unwrap_or_default();
                    out.push_str(&format!("\n{indent}make {} := {made_by}", step.key));
                    if let Some(subplan) = &step.subplan {
                        let roots = keys_string(subplan.roots(), ", ");
                        out.push_str(&format!("\n{indent}  each run, for {roots}:"));
                        subplan.render(out, &format!("{indent}    "));
                    }
                    for modification in &step.modifications {
                        out.push_str(&format!("\n{indent}  modify by {}", body(modification)));
                    }
                }
            }
        }
    }

    /// The dependency graph of the plan in the Graphviz language: a node per step and an edge
    /// from every step to each step it depends on.
    pub fn to_dot(&self) -> String {
        let mut out = String::from(
            "digraph plan {\n  rankdir=LR;\n  node [shape=box, fontname=\"monospace\"];\n",
        );
        for (i, step) in self.data.steps.iter().enumerate() {
            // the lines of the label; a line break of the label is the two characters `\n`
            let mut lines = vec![step.key.to_string()];
            match step.kind {
                StepKind::Import => lines.push("(imported)".to_string()),
                StepKind::Local => lines.push("(local)".to_string()),
                StepKind::Set => lines.push(format!("({} elements)", step.elements.len())),
                StepKind::Make => {
                    if let Some(binding) = &step.binding {
                        lines.push(binding.implementation().unwrap_or("subcontext").to_string());
                        if !binding.tags().is_empty() {
                            lines.push(format!("{{{}}}", choices_string(binding.tags())));
                        }
                    }
                }
            }
            let label: Vec<String> = lines.iter().map(|line| dot_escaped(line)).collect();
            let label = label.join("\\n");
            let attributes = if self.data.roots.contains(&step.key) {
                ", style=bold"
            } else if step.kind == StepKind::Import {
                ", style=dashed"
            } else {
                ""
            };
            out.push_str(&format!("  n{i} [label=\"{label}\"{attributes}];\n"));
        }
        for (i, step) in self.data.steps.iter().enumerate() {
            for dependency in &step.dependencies {
                if let Some(target) = self.data.index.get(dependency) {
                    out.push_str(&format!("  n{i} -> n{target};\n"));
                }
            }
        }
        out.push_str("}\n");
        out
    }
}

/// A text as it stands inside a quoted string of the Graphviz language.
fn dot_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

/// What a binding does, its condition and where it is defined.
fn body(binding: &Binding) -> String {
    let (description, origin) = (binding.describe_body(), binding.origin());
    if binding.tags().is_empty() {
        format!("{description} ({origin})")
    } else {
        format!(
            "{description} {{{}}} ({origin})",
            choices_string(binding.tags())
        )
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = format!(
            "plan for {} under the activation {}",
            keys_string(&self.data.roots, ", "),
            self.data.activation
        );
        self.render(&mut out, "  ");
        f.write_str(&out)
    }
}

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
