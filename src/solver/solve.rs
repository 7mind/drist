//! Planning the roots under one activation.

use std::fmt;

use super::problem::{Compiled, Kind, ProblemError, State, eval, strict_subset};

/// The status of a key in a [`Solution`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    /// No selected binding leads to the key from the roots.
    Unreached,
    /// A definition was selected, or the key is a set.
    Bound,
    /// Nothing binds the key here and the outside provides it.
    Imported,
    /// Nothing binds the key here and its fallback key stands in.
    Delegated,
    /// An issue was recorded for the key; its dependencies were not followed.
    Failed,
}

/// The class of a planning failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueKind {
    /// A reached key has no selectable binding, is not provided and has no fallback.
    Missing,
    /// Several bindings remain and none is satisfied and strictly more specific than all others.
    Conflict,
    /// A set element is tagged on an axis that has no choice.
    UndeterminedElement,
    /// A mutator is tagged on an axis that has no choice.
    UndeterminedMutator,
    /// Mutators apply to a key that has no selected definition.
    MutatorWithoutDefinition,
    /// The selected bindings depend on each other in a circle.
    Cycle,
}

impl fmt::Display for IssueKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            IssueKind::Missing => "missing binding",
            IssueKind::Conflict => "conflicting bindings",
            IssueKind::UndeterminedElement => "set element on an unset axis",
            IssueKind::UndeterminedMutator => "mutator on an unset axis",
            IssueKind::MutatorWithoutDefinition => "mutator without a definition",
            IssueKind::Cycle => "dependency cycle",
        })
    }
}

/// One planning failure.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Issue {
    /// The class of the failure.
    pub kind: IssueKind,
    /// The key that failed; for a cycle, its first key.
    pub key: usize,
    /// The candidates in conflict, the undetermined element or mutator, or the mutators that lack
    /// a definition.
    pub bindings: Vec<usize>,
    /// The unset axis of an undetermined element or mutator.
    pub axis: Option<usize>,
    /// The keys of a cycle; each depends on the next and the last on the first.
    pub cycle: Vec<usize>,
}

impl Issue {
    fn new(kind: IssueKind, key: usize, bindings: Vec<usize>, axis: Option<usize>) -> Issue {
        Issue {
            kind,
            key,
            bindings,
            axis,
            cycle: Vec::new(),
        }
    }
}

/// The outcome of planning under one activation. Every per-key vector has one element per key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Solution {
    /// The status of every key.
    pub status: Vec<Status>,
    /// The selected `Define` binding of a key.
    pub def: Vec<Option<usize>>,
    /// The applied mutators of a key in declaration order.
    pub mutators: Vec<Vec<usize>>,
    /// The active elements of a set key in declaration order.
    pub members: Vec<Vec<usize>>,
    /// The reached keys that did not fail, every key after its dependencies. It is meaningful only
    /// when there are no issues.
    pub order: Vec<usize>,
    /// The key through which a key was first reached; none for a root and an unreached key.
    pub parent: Vec<Option<usize>>,
    /// The definitions that were selected as sole candidates while one of their axes was unset.
    /// Completing the activation can remove them, never replace them.
    pub undetermined: Vec<usize>,
    /// The failures, in the order in which they were found.
    pub issues: Vec<Issue>,
}

impl Solution {
    /// Reports whether planning succeeded.
    pub fn ok(&self) -> bool {
        self.issues.is_empty()
    }

    /// The keys from a root down to `key`, following first-reach parents.
    ///
    /// Precondition: `key` is a key of the problem.
    pub fn path(&self, key: usize) -> Vec<usize> {
        let mut rev = Vec::new();
        let mut at = Some(key);
        while let Some(k) = at {
            rev.push(k);
            if rev.len() > self.parent.len() {
                // a corrupted parent chain must not loop forever
                break;
            }
            at = self.parent[k];
        }
        rev.reverse();
        rev
    }
}

/// The resolution of a single key under an activation.
#[derive(Debug)]
pub(crate) struct Resolution {
    pub(crate) status: Status,
    pub(crate) def: Option<usize>,
    pub(crate) mutators: Vec<usize>,
    pub(crate) members: Vec<usize>,
    /// Weak elements whose tags are satisfied; membership depends on strong reachability.
    pub(crate) weak: Vec<usize>,
    pub(crate) undetermined: bool,
    pub(crate) issues: Vec<Issue>,
    /// The axis on which the outcome is not decided yet; only in split mode.
    pub(crate) split: Option<usize>,
}

impl Resolution {
    fn empty() -> Resolution {
        Resolution {
            status: Status::Unreached,
            def: None,
            mutators: Vec::new(),
            members: Vec::new(),
            weak: Vec::new(),
            undetermined: false,
            issues: Vec::new(),
            split: None,
        }
    }

    fn split(axis: Option<usize>) -> Resolution {
        Resolution {
            split: axis,
            ..Resolution::empty()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Colour {
    White,
    Grey,
    Black,
}

/// An unfinished visit of a key while planning.
struct Visit {
    key: usize,
    deps: Vec<usize>,
    next: usize,
    failed: bool,
}

impl Compiled {
    /// Applies the selection rule to one key.
    ///
    /// In split mode an undetermined binding is not decided: its axis is returned in `split` and
    /// the caller examines every choice of it. That is how the verifier keeps its regions uniform.
    pub(crate) fn resolve(
        &self,
        key: usize,
        act: &[Option<usize>],
        split_mode: bool,
    ) -> Resolution {
        let mut r = Resolution::empty();
        let p = &self.problem;

        if p.is_set[key] {
            r.status = Status::Bound;
            for &e in &self.elems[key] {
                match eval(&p.bindings[e].tags, act) {
                    (State::Satisfied, _) => {
                        if p.bindings[e].kind == Kind::WeakElement {
                            r.weak.push(e);
                        } else {
                            r.members.push(e);
                        }
                    }
                    (State::Undetermined, axis) => {
                        if split_mode {
                            return Resolution::split(axis);
                        }
                        r.issues.push(Issue::new(
                            IssueKind::UndeterminedElement,
                            key,
                            vec![e],
                            axis,
                        ));
                    }
                    (State::Contradicted, _) => {}
                }
            }
            if !r.issues.is_empty() {
                r.status = Status::Failed;
                r.members.clear();
                r.weak.clear();
            }
            return r;
        }

        // definitions: drop the contradicted ones
        let mut valid = Vec::new();
        let mut sole = State::Satisfied;
        for &d in &self.defs[key] {
            let (st, axis) = eval(&p.bindings[d].tags, act);
            if st == State::Contradicted {
                continue;
            }
            if st == State::Undetermined && split_mode {
                return Resolution::split(axis);
            }
            valid.push(d);
            sole = st;
        }
        let mut conflict = false;
        match valid.len() {
            0 => {}
            1 => {
                r.def = Some(valid[0]);
                r.undetermined = sole == State::Undetermined;
            }
            _ => {
                // one binding wins iff its tags strictly include the tags of every other candidate
                // and all its axes are chosen
                r.def = valid.iter().copied().find(|&cand| {
                    eval(&p.bindings[cand].tags, act).0 == State::Satisfied
                        && valid.iter().all(|&other| {
                            other == cand
                                || strict_subset(&p.bindings[other].tags, &p.bindings[cand].tags)
                        })
                });
                if r.def.is_none() {
                    conflict = true;
                    r.issues
                        .push(Issue::new(IssueKind::Conflict, key, valid, None));
                }
            }
        }

        for &m in &self.muts[key] {
            match eval(&p.bindings[m].tags, act) {
                (State::Satisfied, _) => r.mutators.push(m),
                (State::Undetermined, axis) => {
                    if split_mode {
                        return Resolution::split(axis);
                    }
                    r.issues.push(Issue::new(
                        IssueKind::UndeterminedMutator,
                        key,
                        vec![m],
                        axis,
                    ));
                }
                (State::Contradicted, _) => {}
            }
        }

        if r.issues.is_empty() {
            if r.def.is_some() {
                r.status = Status::Bound;
            } else if !conflict && !r.mutators.is_empty() {
                r.issues.push(Issue::new(
                    IssueKind::MutatorWithoutDefinition,
                    key,
                    r.mutators.clone(),
                    None,
                ));
            } else if !conflict {
                if p.fallback[key].is_some() {
                    r.status = Status::Delegated;
                } else if p.provided[key] {
                    r.status = Status::Imported;
                } else {
                    r.issues
                        .push(Issue::new(IssueKind::Missing, key, Vec::new(), None));
                }
            }
        }
        if !r.issues.is_empty() {
            r.status = Status::Failed;
            r.def = None;
            r.mutators.clear();
            r.undetermined = false;
        }
        r
    }

    /// The dependencies of a resolved key, in declaration order, possibly with repetitions.
    pub(crate) fn dependencies(&self, key: usize, r: &Resolution, mut visit: impl FnMut(usize)) {
        let p = &self.problem;
        match r.status {
            Status::Delegated => {
                let fallback = p.fallback[key].expect("invariant: a delegated key has a fallback");
                visit(fallback);
            }
            Status::Bound => {
                let selected = r
                    .def
                    .iter()
                    .chain(r.mutators.iter())
                    .chain(r.members.iter());
                for &b in selected {
                    for &d in &p.bindings[b].deps {
                        visit(d);
                    }
                }
            }
            Status::Unreached | Status::Imported | Status::Failed => {}
        }
    }

    pub(crate) fn dependency_list(&self, key: usize, r: &Resolution) -> Vec<usize> {
        let mut deps = Vec::new();
        self.dependencies(key, r, |d| deps.push(d));
        deps
    }

    /// Resolves the graph without weak edges. Looking at the keys visited so far while planning
    /// instead would make membership depend on the order in which the roots are visited.
    fn strong_reach(&self, act: &[Option<usize>]) -> Vec<Status> {
        let mut status = vec![Status::Unreached; self.problem.keys];
        let mut pending: Vec<usize> = self.problem.roots.iter().rev().copied().collect();
        while let Some(key) = pending.pop() {
            if status[key] != Status::Unreached {
                continue;
            }
            let r = self.resolve(key, act, false);
            status[key] = r.status;
            let first = pending.len();
            self.dependencies(key, &r, |d| pending.push(d));
            pending[first..].reverse();
        }
        status
    }

    /// Plans the roots under an activation, which may be partial. It does not stop at the first
    /// failure: a failed key is recorded and the keys reached through other bindings are still
    /// resolved. It fails only for an activation that does not fit the problem.
    pub fn solve(&self, activation: &[Option<usize>]) -> Result<Solution, ProblemError> {
        self.check_activation(activation)?;
        let strong = if self.weak.is_empty() {
            Vec::new()
        } else {
            self.strong_reach(activation)
        };
        let n = self.problem.keys;
        let s = Solution {
            status: vec![Status::Unreached; n],
            def: vec![None; n],
            mutators: vec![Vec::new(); n],
            members: vec![Vec::new(); n],
            order: Vec::new(),
            parent: vec![None; n],
            undetermined: Vec::new(),
            issues: Vec::new(),
        };
        let mut planner = Planner {
            compiled: self,
            activation,
            strong,
            solution: s,
            colour: vec![Colour::White; n],
            path: Vec::new(),
            visits: Vec::new(),
        };
        for &root in &self.problem.roots {
            planner.enter(root, None);
            planner.run();
        }
        Ok(planner.solution)
    }
}

/// The state of a depth-first walk from the roots while planning.
struct Planner<'a> {
    compiled: &'a Compiled,
    activation: &'a [Option<usize>],
    /// The status of every key in the graph without weak edges; empty without weak elements.
    strong: Vec<Status>,
    solution: Solution,
    colour: Vec<Colour>,
    /// The keys on the current path, from a root.
    path: Vec<usize>,
    visits: Vec<Visit>,
}

impl Planner<'_> {
    fn enter(&mut self, key: usize, parent: Option<usize>) {
        let c = self.compiled;
        let s = &mut self.solution;
        match self.colour[key] {
            Colour::Black => return,
            Colour::Grey => {
                // the key is on the current path: everything from it to the top is a cycle
                if let Some(i) = self.path.iter().position(|&k| k == key) {
                    s.issues.push(Issue {
                        kind: IssueKind::Cycle,
                        key,
                        bindings: Vec::new(),
                        axis: None,
                        cycle: self.path[i..].to_vec(),
                    });
                }
                return;
            }
            Colour::White => {}
        }
        self.colour[key] = Colour::Grey;
        self.path.push(key);
        s.parent[key] = parent;

        let mut r = c.resolve(key, self.activation, false);
        if !r.weak.is_empty() {
            for &e in &r.weak {
                if self.strong[c.problem.bindings[e].deps[0]] == Status::Bound {
                    r.members.push(e);
                }
            }
            // binding indices are declaration order
            r.members.sort_unstable();
        }
        let deps = c.dependency_list(key, &r);
        let failed = r.status == Status::Failed;
        s.status[key] = r.status;
        s.def[key] = r.def;
        s.issues.append(&mut r.issues);
        if r.undetermined {
            s.undetermined.push(
                r.def
                    .expect("invariant: an undetermined selection has a definition"),
            );
        }
        s.mutators[key] = r.mutators;
        s.members[key] = r.members;
        self.visits.push(Visit {
            key,
            deps,
            next: 0,
            failed,
        });
    }

    /// Finishes the visits that were entered.
    fn run(&mut self) {
        while let Some(top) = self.visits.last_mut() {
            if top.next < top.deps.len() {
                let dep = top.deps[top.next];
                top.next += 1;
                let parent = top.key;
                self.enter(dep, Some(parent));
                continue;
            }
            let key = top.key;
            let failed = top.failed;
            self.visits.pop();
            self.path.pop();
            self.colour[key] = Colour::Black;
            if !failed {
                self.solution.order.push(key);
            }
        }
    }
}
