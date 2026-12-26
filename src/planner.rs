//! The planner: translates a module into a problem of the solver, and the answer back.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::axis::{Activation, AxisInfo, AxisSpace, Choice, conjunction_defects};
use crate::binding::{Binding, BindingKind};
use crate::error::{DefinitionError, DefinitionErrors, Error};
use crate::functoid::unique_keys;
use crate::issue::{Issue, IssueKind, PlanningError};
use crate::key::DIKey;
use crate::module::{Module, axis_errors};
use crate::plan::{Plan, Step, StepKind};
use crate::solver;

/// The components that a plan is made for, or that verification examines: the roots.
///
/// ```
/// use drist::{DIKey, Roots};
/// struct Server;
/// struct Database;
///
/// let roots = Roots::of::<Server>().and_named::<Database>("replica");
/// assert_eq!(roots.keys(), [DIKey::of::<Server>(), DIKey::named::<Database>("replica")]);
/// ```
///
/// The roots are a set: a key that is given several times is one root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    keys: Vec<DIKey>,
}

impl Roots {
    /// The unnamed key of `T` as the only root.
    pub fn of<T: ?Sized + 'static>() -> Roots {
        Roots::default().and::<T>()
    }

    /// The named key of `T` as the only root.
    pub fn named<T: ?Sized + 'static>(name: impl Into<std::sync::Arc<str>>) -> Roots {
        Roots::default().and_named::<T>(name)
    }

    /// The given keys as roots.
    pub fn keys_of(keys: impl IntoIterator<Item = DIKey>) -> Roots {
        Roots {
            keys: unique_keys(keys),
        }
    }

    /// The roots, and the unnamed key of `T`.
    pub fn and<T: ?Sized + 'static>(self) -> Roots {
        self.and_key(DIKey::of::<T>())
    }

    /// The roots, and the named key of `T`.
    pub fn and_named<T: ?Sized + 'static>(self, name: impl Into<std::sync::Arc<str>>) -> Roots {
        self.and_key(DIKey::named::<T>(name))
    }

    /// The roots, and a further key.
    pub fn and_key(mut self, key: DIKey) -> Roots {
        if !self.keys.contains(&key) {
            self.keys.push(key);
        }
        self
    }

    /// The keys, each once, in the order in which they were given.
    pub fn keys(&self) -> &[DIKey] {
        &self.keys
    }
}

impl From<DIKey> for Roots {
    fn from(key: DIKey) -> Roots {
        Roots { keys: vec![key] }
    }
}

impl From<Vec<DIKey>> for Roots {
    fn from(keys: Vec<DIKey>) -> Roots {
        Roots::keys_of(keys)
    }
}

impl From<&[DIKey]> for Roots {
    fn from(keys: &[DIKey]) -> Roots {
        Roots::keys_of(keys.iter().cloned())
    }
}

impl<const N: usize> From<[DIKey; N]> for Roots {
    fn from(keys: [DIKey; N]) -> Roots {
        Roots::keys_of(keys)
    }
}

impl From<&Roots> for Roots {
    fn from(roots: &Roots) -> Roots {
        roots.clone()
    }
}

/// A scope of keys: scope 0 is the module itself, and every binding of a subcontext opens a
/// scope for the module of that subcontext.
struct Scope {
    /// The scope in which the subcontext is bound; `None` for the module itself.
    parent: Option<usize>,
    /// The key of the subcontext, which is available inside it.
    own: Option<DIKey>,
    /// The keys that the caller of a run supplies.
    locals: Vec<DIKey>,
    /// What a run of the subcontext needs in the end.
    roots: Vec<DIKey>,
    /// The keys of the scope, as indices of the problem.
    keys: Vec<usize>,
}

/// A module translated into a problem of the solver, with what is needed to translate the
/// answer back.
pub(crate) struct CompiledModule {
    /// The scope and the key of every key of the problem.
    keys: Vec<(usize, DIKey)>,
    scopes: Vec<Scope>,
    axes: Vec<AxisInfo>,
    /// The binding of the module behind every binding of the problem.
    pub bindings: Vec<Binding>,
    /// The position of that binding in its module.
    position: Vec<usize>,
    /// The scope that the binding of a subcontext opens.
    opens: Vec<Option<usize>>,
    /// The position of the first binding of a key in its module.
    first: Vec<usize>,
    /// A binding of every set key, which knows how to assemble the set: its declaration or one
    /// of its elements, since a module may hold elements without the declaration.
    declaration: HashMap<usize, Binding>,
    pub solver: solver::Compiled,
}

/// Where a key without bindings in its module stands in the order of construction.
const NO_POSITION: usize = usize::MAX;

struct Compiler<'a> {
    space: &'a AxisSpace,
    keys: Vec<(usize, DIKey)>,
    key_index: HashMap<(usize, DIKey), usize>,
    scopes: Vec<Scope>,
    bindings: Vec<Binding>,
    position: Vec<usize>,
    opens: Vec<Option<usize>>,
    first: HashMap<usize, usize>,
    is_set: HashMap<usize, bool>,
    declaration: HashMap<usize, Binding>,
    problem: solver::Problem,
}

impl Compiler<'_> {
    fn key(&mut self, scope: usize, key: &DIKey) -> usize {
        if let Some(&index) = self.key_index.get(&(scope, key.clone())) {
            return index;
        }
        let index = self.keys.len();
        self.key_index.insert((scope, key.clone()), index);
        self.keys.push((scope, key.clone()));
        self.scopes[scope].keys.push(index);
        index
    }

    fn points(&self, choices: &[Choice]) -> Vec<solver::Point> {
        points(self.space, choices)
    }

    fn add(&mut self, scope: usize, module: &Module) {
        for (position, binding) in module.bindings().iter().enumerate() {
            let key = self.key(scope, binding.key());
            self.first.entry(key).or_insert(position);
            let kind = match binding.kind() {
                BindingKind::Set => {
                    self.is_set.insert(key, true);
                    self.declaration
                        .entry(key)
                        .or_insert_with(|| binding.clone());
                    continue;
                }
                BindingKind::Element => {
                    self.is_set.insert(key, true);
                    self.declaration
                        .entry(key)
                        .or_insert_with(|| binding.clone());
                    solver::Kind::Element
                }
                BindingKind::WeakElement => {
                    self.is_set.insert(key, true);
                    self.declaration
                        .entry(key)
                        .or_insert_with(|| binding.clone());
                    solver::Kind::WeakElement
                }
                BindingKind::Modify => solver::Kind::Mutate,
                BindingKind::Make => solver::Kind::Define,
            };
            let tags = self.points(binding.tags());
            let mut deps = Vec::new();
            let mut opens = None;
            if let Some(sub) = &binding.0.sub {
                // the subcontext needs what its runs need
                let nested = self.scopes.len();
                self.scopes.push(Scope {
                    parent: Some(scope),
                    own: Some(binding.key().clone()),
                    locals: sub.locals.clone(),
                    roots: sub.roots(),
                    keys: Vec::new(),
                });
                for root in sub.roots() {
                    deps.push(self.key(nested, &root));
                }
                opens = Some(nested);
            } else {
                for dependency in binding.dependencies() {
                    // a modification receives the component it modifies; that is no dependency
                    if binding.kind() == BindingKind::Modify && dependency == *binding.key() {
                        continue;
                    }
                    deps.push(self.key(scope, &dependency));
                }
            }
            self.problem.bindings.push(solver::Binding {
                key,
                kind,
                tags,
                deps,
            });
            self.bindings.push(binding.clone());
            self.position.push(position);
            self.opens.push(opens);
            if let (Some(nested), Some(sub)) = (opens, &binding.0.sub) {
                self.add(nested, &sub.module);
            }
        }
    }
}

fn points(space: &AxisSpace, choices: &[Choice]) -> Vec<solver::Point> {
    choices
        .iter()
        .map(|choice| solver::Point {
            axis: space
                .index_of(&choice.axis())
                .expect("invariant: the axis of a validated choice is in the axis space"),
            choice: choice.index(),
        })
        .collect()
}

/// Translates a module without definition errors. `provided` tells which keys are available
/// from outside.
///
/// The module of a subcontext becomes a scope of its own inside the same problem. A key of such
/// a scope that nothing binds there falls back to the same key of the enclosing scope; the
/// local dependencies and the subcontext itself are available without a binding. That is all it
/// takes for planning and verification to cover subcontexts.
pub(crate) fn compile(
    module: &Module,
    roots: &[DIKey],
    space: &AxisSpace,
    provided: &dyn Fn(&DIKey) -> bool,
) -> CompiledModule {
    let mut compiler = Compiler {
        space,
        keys: Vec::new(),
        key_index: HashMap::new(),
        scopes: vec![Scope {
            parent: None,
            own: None,
            locals: Vec::new(),
            roots: Vec::new(),
            keys: Vec::new(),
        }],
        bindings: Vec::new(),
        position: Vec::new(),
        opens: Vec::new(),
        first: HashMap::new(),
        is_set: HashMap::new(),
        declaration: HashMap::new(),
        problem: solver::Problem {
            axes: space.axes.iter().map(|axis| axis.choices().len()).collect(),
            keys: 0,
            bindings: Vec::new(),
            is_set: Vec::new(),
            provided: Vec::new(),
            fallback: Vec::new(),
            roots: Vec::new(),
        },
    };
    compiler.add(0, module);
    for root in roots {
        let index = compiler.key(0, root);
        compiler.problem.roots.push(index);
    }

    // a fallback may add a key to the enclosing scope, so the keys grow while they are visited
    let mut first = Vec::new();
    let mut index = 0;
    while index < compiler.keys.len() {
        let (scope, key) = compiler.keys[index].clone();
        let (mut available, mut fallback) = (false, None);
        let (parent, local) = {
            let scope = &compiler.scopes[scope];
            (
                scope.parent,
                scope.locals.contains(&key) || scope.own.as_ref() == Some(&key),
            )
        };
        match parent {
            None => available = provided(&key),
            Some(_) if local => available = true,
            Some(parent) => fallback = Some(compiler.key(parent, &key)),
        }
        compiler
            .problem
            .is_set
            .push(compiler.is_set.get(&index).copied().unwrap_or(false));
        compiler.problem.provided.push(available);
        compiler.problem.fallback.push(fallback);
        first.push(compiler.first.get(&index).copied().unwrap_or(NO_POSITION));
        index += 1;
    }
    compiler.problem.keys = compiler.keys.len();
    // the module passed validation, so a refusal here is a defect of the translation above
    let solver = solver::Compiled::new(compiler.problem).unwrap_or_else(|error| {
        panic!("drist: internal error: the planner built an invalid problem: {error}")
    });
    CompiledModule {
        keys: compiler.keys,
        scopes: compiler.scopes,
        axes: space.axes.clone(),
        bindings: compiler.bindings,
        position: compiler.position,
        opens: compiler.opens,
        first,
        declaration: compiler.declaration,
        solver,
    }
}

impl CompiledModule {
    /// Translates an activation whose axes are in the space the module was compiled with.
    pub fn activation(&self, activation: &Activation) -> solver::Activation {
        let mut out = vec![None; self.axes.len()];
        for choice in activation.choices() {
            let axis = self
                .axes
                .iter()
                .position(|a| *a == choice.axis())
                .expect("invariant: the axis of a validated choice is in the axis space");
            out[axis] = Some(choice.index());
        }
        out
    }

    /// Translates an activation of the solver back; axes without a choice are left out.
    pub fn activation_of(&self, activation: &[Option<usize>]) -> Activation {
        let mut out = Activation::empty();
        for (axis, choice) in activation.iter().enumerate() {
            if let Some(index) = choice {
                let name = self.axes[axis].choices()[*index];
                let choice = self.axes[axis]
                    .choice(name)
                    .expect("invariant: the solver answers with choices of the problem");
                out = out.with(choice);
            }
        }
        out
    }

    pub fn key_of(&self, index: usize) -> &DIKey {
        &self.keys[index].1
    }

    fn keys_of(&self, indices: &[usize]) -> Vec<DIKey> {
        indices.iter().map(|&k| self.keys[k].1.clone()).collect()
    }

    /// Translates a path through the scopes. Where a key of a subcontext falls back to the same
    /// key of the enclosing module, the key is named once.
    fn path_of(&self, indices: &[usize]) -> Vec<DIKey> {
        let mut out: Vec<DIKey> = Vec::with_capacity(indices.len());
        for &k in indices {
            let key = &self.keys[k].1;
            if out.last() != Some(key) {
                out.push(key.clone());
            }
        }
        out
    }

    fn views(&self, bindings: &[usize]) -> Vec<Binding> {
        bindings.iter().map(|&b| self.bindings[b].clone()).collect()
    }

    /// Translates one failure of a solution.
    pub fn issue(&self, solution: &solver::Solution, issue: &solver::Issue) -> Issue {
        let problem = self.solver.problem();
        let mut bindings = self.views(&issue.bindings);
        // the bindings of a key that ask for another key
        let mut asking = |key: usize, dependency: usize| {
            for binding in selected(solution, key) {
                if problem.bindings[binding].deps.contains(&dependency) {
                    bindings.push(self.bindings[binding].clone());
                }
            }
        };
        let mut axis = None;
        let mut cycle = Vec::new();
        let kind = match issue.kind {
            solver::IssueKind::Missing => {
                // who asks for it: past the keys of subcontexts that only pass the question on
                let (mut child, mut parent) = (issue.key, solution.parent[issue.key]);
                while let Some(p) = parent {
                    if solution.status[p] != solver::Status::Delegated {
                        break;
                    }
                    (child, parent) = (p, solution.parent[p]);
                }
                if let Some(parent) = parent {
                    asking(parent, child);
                }
                IssueKind::MissingBinding
            }
            solver::IssueKind::Conflict => IssueKind::ConflictingBindings,
            solver::IssueKind::UndeterminedElement | solver::IssueKind::UndeterminedMutator => {
                axis = issue.axis.map(|a| self.axes[a].name());
                IssueKind::UnsetAxis
            }
            solver::IssueKind::MutatorWithoutDefinition => IssueKind::ModificationWithoutBinding,
            solver::IssueKind::Cycle => {
                cycle = self.path_of(&issue.cycle);
                for (i, &key) in issue.cycle.iter().enumerate() {
                    asking(key, issue.cycle[(i + 1) % issue.cycle.len()]);
                }
                IssueKind::DependencyCycle
            }
        };
        Issue {
            kind,
            key: self.keys[issue.key].1.clone(),
            path: self.path_of(&solution.path(issue.key)),
            bindings,
            axis,
            cycle,
        }
    }

    /// Lists the reached keys among the given ones of a successful solution so that every key
    /// comes after its dependencies. Among the keys that could come next, the one that the
    /// module defines first is taken; what comes from outside precedes everything.
    fn order(
        &self,
        keys: &[usize],
        solution: &solver::Solution,
        dependencies: &dyn Fn(usize) -> Vec<usize>,
    ) -> Vec<usize> {
        let count = self.keys.len();
        let mut waiting = vec![0usize; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];
        // a key from outside has no position and comes first; the others by position, then by key
        let mut priority: Vec<Option<usize>> = vec![None; count];
        let mut ready = BinaryHeap::new();
        let mut reached = 0;
        for &key in keys {
            if solution.status[key] == solver::Status::Unreached {
                continue;
            }
            reached += 1;
            if solution.status[key] == solver::Status::Bound {
                priority[key] = Some(match solution.def[key] {
                    Some(definition) => self.position[definition],
                    None => self.first[key],
                });
            }
            let needed = dependencies(key);
            waiting[key] = needed.len();
            for dependency in &needed {
                dependents[*dependency].push(key);
            }
            if needed.is_empty() {
                ready.push(Reverse((priority[key], key)));
            }
        }
        let mut out = Vec::with_capacity(reached);
        while let Some(Reverse((_, key))) = ready.pop() {
            out.push(key);
            for &dependent in &dependents[key] {
                waiting[dependent] -= 1;
                if waiting[dependent] == 0 {
                    ready.push(Reverse((priority[dependent], dependent)));
                }
            }
        }
        out
    }

    /// Builds the plan of a successful solution.
    pub fn plan(
        &self,
        activation: &Activation,
        roots: &[DIKey],
        solution: &solver::Solution,
    ) -> Plan {
        self.scope_plan(0, activation, roots, solution)
    }

    /// Builds the plan of one scope: of the module itself, or of the runs of a subcontext.
    fn scope_plan(
        &self,
        scope: usize,
        activation: &Activation,
        roots: &[DIKey],
        solution: &solver::Solution,
    ) -> Plan {
        let problem = self.solver.problem();
        // the dependencies of a key of the scope, as far as they are keys of the scope
        let dependencies = |key: usize| -> Vec<usize> {
            let mut out: Vec<usize> = Vec::new();
            let mut add = |dependency: usize| {
                if self.keys[dependency].0 == scope && !out.contains(&dependency) {
                    out.push(dependency);
                }
            };
            for binding in selected(solution, key) {
                match self.opens[binding] {
                    // a subcontext needs, in this scope, what its runs take from it
                    Some(nested) => {
                        for &k in &self.scopes[nested].keys {
                            if solution.status[k] == solver::Status::Delegated {
                                add(problem.fallback[k]
                                    .expect("invariant: a delegated key has a fallback"));
                            }
                        }
                    }
                    None => problem.bindings[binding].deps.iter().for_each(|&d| add(d)),
                }
            }
            out
        };
        let mut steps = Vec::new();
        for key in self.order(&self.scopes[scope].keys, solution, &dependencies) {
            let name = self.keys[key].1.clone();
            let mut step = Step {
                key: name.clone(),
                kind: StepKind::Make,
                dependencies: self.keys_of(&dependencies(key)),
                binding: None,
                modifications: Vec::new(),
                declaration: None,
                elements: Vec::new(),
                subplan: None,
            };
            match solution.status[key] {
                solver::Status::Imported if self.scopes[scope].locals.contains(&name) => {
                    step.kind = StepKind::Local
                }
                solver::Status::Imported | solver::Status::Delegated => {
                    step.kind = StepKind::Import
                }
                _ if problem.is_set[key] => {
                    step.kind = StepKind::Set;
                    step.declaration = self.declaration.get(&key).cloned();
                    step.elements = self.views(&solution.members[key]);
                }
                _ => {
                    let definition = solution.def[key]
                        .expect("invariant: a bound key that is no set has a definition");
                    step.binding = Some(self.bindings[definition].clone());
                    step.modifications = self.views(&solution.mutators[key]);
                    if let Some(nested) = self.opens[definition] {
                        let roots = self.scopes[nested].roots.clone();
                        step.subplan = Some(self.scope_plan(nested, activation, &roots, solution));
                    }
                }
            }
            steps.push(step);
        }
        let mut undetermined: Vec<Binding> = solution
            .undetermined
            .iter()
            .filter(|&&b| self.keys[problem.bindings[b].key].0 == scope)
            .map(|&b| self.bindings[b].clone())
            .collect();
        // a completion of the activation changes the plan of a run as much as this plan
        for subplan in steps.iter().filter_map(|step: &Step| step.subplan.as_ref()) {
            for binding in subplan.undetermined() {
                if !undetermined.contains(binding) {
                    undetermined.push(binding.clone());
                }
            }
        }
        Plan::new(activation.clone(), roots.to_vec(), steps, undetermined)
    }
}

/// The bindings that a solution uses for a key: its definition, its modifications and its
/// elements.
fn selected(solution: &solver::Solution, key: usize) -> Vec<usize> {
    let mut out: Vec<usize> = solution.def[key].into_iter().collect();
    out.extend(&solution.mutators[key]);
    out.extend(&solution.members[key]);
    out
}

/// Checks the definitions of a module together with the choices of a call, and returns the axes
/// that both mention.
pub(crate) fn validated_space(
    module: &Module,
    conjunctions: &[&[Choice]],
) -> Result<AxisSpace, DefinitionErrors> {
    let mut space = AxisSpace::default();
    let mut errors = module.definition_errors(&mut space);
    for conjunction in conjunctions {
        space.add(conjunction);
        for defect in conjunction_defects(conjunction) {
            errors.push(DefinitionError {
                key: None,
                origin: None,
                message: defect,
            });
        }
    }
    errors.extend(axis_errors(&space));
    if errors.is_empty() {
        Ok(space)
    } else {
        Err(DefinitionErrors(errors))
    }
}

/// Plans the roots of a module under an activation; `provided` tells which keys come from
/// outside.
pub(crate) fn plan(
    module: &Module,
    activation: &Activation,
    roots: &[DIKey],
    provided: &dyn Fn(&DIKey) -> bool,
) -> Result<Plan, Error> {
    let space = validated_space(module, &[activation.choices()])?;
    let compiled = compile(module, roots, &space, provided);
    let solution = compiled
        .solver
        .solve(&compiled.activation(activation))
        .unwrap_or_else(|error| {
            panic!("drist: internal error: the planner built an invalid activation: {error}")
        });
    if !solution.ok() {
        let issues = solution
            .issues
            .iter()
            .map(|issue| compiled.issue(&solution, issue))
            .collect();
        return Err(Error::Planning(PlanningError {
            activation: activation.clone(),
            roots: roots.to_vec(),
            issues,
        }));
    }
    Ok(compiled.plan(activation, roots, &solution))
}
