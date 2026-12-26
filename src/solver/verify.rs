//! Deciding whether planning succeeds under every permitted complete activation.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use super::problem::{Activation, Compiled, Kind, Point, ProblemError, State, eval, with};
use super::solve::{Issue, IssueKind, Status};

/// The number of pairs of a key and a partial activation that [`Compiled::verify`] examines before
/// it gives up, unless the options say otherwise.
pub const DEFAULT_BUDGET: usize = 4_000_000;

/// The options of [`Compiled::verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyOptions {
    /// Forbidden conjunctions of axis points. A complete activation that has all the points of one
    /// of them is not permitted and is not examined.
    pub excluded: Vec<Vec<Point>>,
    /// Bounds the pairs of a key and a partial activation that are examined; 0 means
    /// [`DEFAULT_BUDGET`].
    pub budget: usize,
    /// Keeps every finding as it is made, before duplicates are dropped, in
    /// [`Verdict::all_findings`].
    pub keep_all_findings: bool,
}

/// A failure of planning together with the activations under which it occurs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The failure.
    pub issue: Issue,
    /// A partial activation: under every permitted complete activation that agrees with it,
    /// planning the roots fails with this issue. It has a choice only on the axes that matter.
    pub cube: Activation,
    /// One such complete activation.
    pub example: Activation,
    /// The number of partial activations under which the issue was found; `cube` is the first.
    /// They may overlap. A finding in [`Verdict::all_findings`] counts 0.
    pub regions: usize,
}

/// The outcome of [`Compiled::verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The failures, one per distinct issue, in the order in which they were first found.
    pub findings: Vec<Finding>,
    /// With [`VerifyOptions::keep_all_findings`], every finding as it was made, before duplicates
    /// were dropped; otherwise empty.
    pub all_findings: Vec<Finding>,
    /// Marks the keys that planning reaches under some permitted complete activation.
    pub reached: Vec<bool>,
    /// Marks the bindings that planning selects under some permitted complete activation.
    pub used: Vec<bool>,
    /// The bindings that are never selected although they could be: the key is reached under some
    /// permitted complete activation, and some permitted complete activation satisfies the tags of
    /// the binding. A binding whose tags the exclusions forbid altogether is not listed. Weak
    /// elements are optional and never listed. Empty when incomplete.
    pub unused: Vec<usize>,
    /// Set when the budget was exhausted. The absence of findings then proves nothing.
    pub incomplete: bool,
    /// The number of pairs of a key and a partial activation that were examined.
    pub examined: usize,
}

impl Verdict {
    /// Reports whether verification finished and found no failure.
    #[cfg(test)]
    pub fn ok(&self) -> bool {
        !self.incomplete && self.findings.is_empty()
    }
}

/// Reports that every complete activation that agrees with `specific` also agrees with `general`.
fn subsumes(general: &[Option<usize>], specific: &[Option<usize>]) -> bool {
    general
        .iter()
        .zip(specific)
        .all(|(g, s)| g.is_none() || g == s)
}

/// One partial activation under which a key is reached.
struct Entry {
    cube: Activation,
    examined: bool,
}

/// The identity of an issue among the findings.
type IssueId = (IssueKind, usize, Vec<usize>, Vec<usize>);

struct Verifier<'a> {
    c: &'a Compiled,
    excluded: &'a [Vec<Point>],
    keep_all_findings: bool,
    budget: usize,
    v: Verdict,
    /// Per key, the partial activations under which the key is reached, as an antichain: none of
    /// them subsumes another.
    reach: Vec<Vec<Entry>>,
    /// For the two ends of each weak edge: where a strong path selects a local binding.
    bound: Vec<Option<Vec<Activation>>>,
    /// Orders the keys so that, cycles apart, a key comes before what it may depend on.
    rank: Vec<usize>,
    succ: Vec<Vec<usize>>,
    queue: BinaryHeap<Reverse<(usize, usize)>>,
    queued: Vec<bool>,
    /// The position of an issue in the findings.
    seen: HashMap<IssueId, usize>,
    stopped: bool,
}

/// An unfinished walk of the cycle search: the choices of the axis a key is refined on, or the
/// dependencies of what was selected for it.
enum Walk {
    Split {
        key: usize,
        cube: Activation,
        axis: usize,
        next: usize,
    },
    Key {
        key: usize,
        cube: Activation,
        /// The dependencies in the component of the key.
        deps: Vec<usize>,
        next_dep: usize,
        /// The targets of the weak elements in the component of the key.
        weak: Vec<usize>,
        next_weak: usize,
        /// The next region in which a strong path binds the current weak target.
        next_bound: usize,
    },
}

impl Compiled {
    /// Decides whether planning the roots succeeds under every permitted complete activation,
    /// without enumerating the activations.
    ///
    /// It computes, for every key, the partial activations under which planning reaches the key.
    /// A partial activation is refined only on the axes that the bindings of the key itself test,
    /// and one that a more general one covers is dropped. Cycles are searched for afterwards,
    /// among the keys that can depend on each other at all.
    ///
    /// It fails only for invalid options. A verdict with `incomplete` set means that the budget was
    /// exhausted.
    pub fn verify(&self, options: &VerifyOptions) -> Result<Verdict, ProblemError> {
        for (i, conj) in options.excluded.iter().enumerate() {
            if let Some(defect) = self.check_exclusion(i, conj) {
                return Err(ProblemError::new(vec![defect]));
            }
        }
        let p = &self.problem;
        let n = p.keys;
        let mut vf = Verifier {
            c: self,
            excluded: &options.excluded,
            keep_all_findings: options.keep_all_findings,
            budget: if options.budget == 0 {
                DEFAULT_BUDGET
            } else {
                options.budget
            },
            v: Verdict {
                findings: Vec::new(),
                all_findings: Vec::new(),
                reached: vec![false; n],
                used: vec![false; p.bindings.len()],
                unused: Vec::new(),
                incomplete: false,
                examined: 0,
            },
            reach: (0..n).map(|_| Vec::new()).collect(),
            bound: vec![None; n],
            rank: vec![0; n],
            succ: vec![Vec::new(); n],
            queue: BinaryHeap::new(),
            queued: vec![false; n],
            seen: HashMap::new(),
            stopped: false,
        };
        for &e in &self.weak {
            let b = &p.bindings[e];
            vf.bound[b.key] = Some(Vec::new());
            vf.bound[b.deps[0]] = Some(Vec::new());
        }
        vf.order();

        let empty: Activation = vec![None; p.axes.len()];
        for &root in &p.roots {
            vf.add(root, empty.clone());
        }
        while !vf.stopped {
            let Some(Reverse((_, key))) = vf.queue.pop() else {
                break;
            };
            vf.queued[key] = false;
            let mut todo = Vec::new();
            for e in vf.reach[key].iter_mut() {
                if !e.examined {
                    e.examined = true;
                    todo.push(e.cube.clone());
                }
            }
            for cube in todo {
                vf.examine(key, cube);
            }
        }
        // Only now are all strong paths known, including ones from other roots.
        if !vf.stopped {
            vf.mark_weak_members();
        }
        if !vf.stopped {
            vf.cycles();
        }
        if !vf.stopped {
            for (i, b) in p.bindings.iter().enumerate() {
                if !vf.v.reached[b.key] || vf.v.used[i] || b.kind == Kind::WeakElement {
                    continue;
                }
                // could the binding apply at all, as far as the exclusions go?
                let mut cube = empty.clone();
                for t in &b.tags {
                    cube[t.axis] = Some(t.choice);
                }
                if vf.permitted(&cube).is_some() {
                    vf.v.unused.push(i);
                }
            }
        }
        Ok(vf.v)
    }
}

impl Verifier<'_> {
    /// Computes the union of all possible dependency edges and ranks the keys in the reverse
    /// postorder of a depth-first walk from the roots.
    fn order(&mut self) {
        let c = self.c;
        let p = &c.problem;
        let mut mark = vec![usize::MAX; p.keys];
        for k in 0..p.keys {
            let groups = [&c.defs[k], &c.muts[k], &c.elems[k]];
            let succ = &mut self.succ[k];
            let mut add = |d: usize| {
                if mark[d] != k {
                    mark[d] = k;
                    succ.push(d);
                }
            };
            for group in groups {
                for &b in group {
                    for &d in &p.bindings[b].deps {
                        add(d);
                    }
                }
            }
            if let Some(f) = p.fallback[k] {
                add(f);
            }
        }
        let mut visited = vec![false; p.keys];
        let mut post = Vec::new();
        let mut walk: Vec<(usize, usize)> = Vec::new();
        for &root in &p.roots {
            if visited[root] {
                continue;
            }
            visited[root] = true;
            walk.push((root, 0));
            while let Some(top) = walk.last_mut() {
                let (k, next) = *top;
                if next < self.succ[k].len() {
                    top.1 += 1;
                    let d = self.succ[k][next];
                    if !visited[d] {
                        visited[d] = true;
                        walk.push((d, 0));
                    }
                    continue;
                }
                walk.pop();
                post.push(k);
            }
        }
        for (i, &k) in post.iter().enumerate() {
            self.rank[k] = post.len() - 1 - i;
        }
    }

    /// Records that a key is reached under a partial activation.
    fn add(&mut self, key: usize, cube: Activation) {
        let entries = &mut self.reach[key];
        let mut covering = false;
        for e in entries.iter() {
            if subsumes(&e.cube, &cube) {
                return; // nothing new
            }
            covering = covering || subsumes(&cube, &e.cube);
        }
        if covering {
            // drop what the new one covers
            entries.retain(|e| !subsumes(&cube, &e.cube));
        }
        entries.push(Entry {
            cube,
            examined: false,
        });
        if !self.queued[key] {
            self.queued[key] = true;
            self.queue.push(Reverse((self.rank[key], key)));
        }
    }

    /// Reports that an exclusion forbids every completion of the cube.
    fn covers(&self, cube: &[Option<usize>]) -> bool {
        self.excluded
            .iter()
            .any(|conj| eval(conj, cube).0 == State::Satisfied)
    }

    /// Finds a complete activation inside the cube that no exclusion forbids.
    fn permitted(&self, cube: &[Option<usize>]) -> Option<Activation> {
        for conj in self.excluded {
            match eval(conj, cube) {
                (State::Satisfied, _) => return None,
                (State::Undetermined, axis) => {
                    // The conjunction can still forbid completions of the cube. That several
                    // conjunctions forbid all of them together is found only by deciding their
                    // axes.
                    let axis = axis.expect("invariant: an undetermined conjunction names its axis");
                    return (0..self.c.problem.axes[axis])
                        .find_map(|ch| self.permitted(&with(cube, axis, ch)));
                }
                (State::Contradicted, _) => {}
            }
        }
        // every conjunction is contradicted: all completions are permitted
        Some(cube.iter().map(|ch| Some(ch.unwrap_or(0))).collect())
    }

    /// Takes one unit of the budget; reports false when there is none left.
    fn spend(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        if self.v.examined >= self.budget {
            self.stopped = true;
            self.v.incomplete = true;
            return false;
        }
        self.v.examined += 1;
        true
    }

    fn report(&mut self, f: Finding) {
        if self.keep_all_findings {
            self.v.all_findings.push(f.clone());
        }
        let id = (
            f.issue.kind,
            f.issue.key,
            f.issue.bindings.clone(),
            f.issue.cycle.clone(),
        );
        let findings = &mut self.v.findings;
        let at = *self.seen.entry(id).or_insert_with(|| {
            findings.push(f);
            findings.len() - 1
        });
        findings[at].regions += 1;
    }

    /// Resolves a key that is reached under the cube.
    fn examine(&mut self, key: usize, cube: Activation) {
        if self.covers(&cube) || !self.spend() {
            return;
        }
        let r = self.c.resolve(key, &cube, true);
        if let Some(axis) = r.split {
            for ch in 0..self.c.problem.axes[axis] {
                self.examine(key, with(&cube, axis, ch));
            }
            return;
        }
        // The cube may be forbidden as a whole although no single exclusion covers it. Then
        // nothing is known here: neither a failure nor that the dependencies are reached.
        let Some(example) = self.permitted(&cube) else {
            return;
        };
        self.v.reached[key] = true;
        if r.status == Status::Failed {
            for issue in r.issues {
                self.report(Finding {
                    issue,
                    cube: cube.clone(),
                    example: example.clone(),
                    regions: 0,
                });
            }
            return;
        }
        for &b in r.def.iter().chain(&r.mutators).chain(&r.members) {
            self.v.used[b] = true;
        }
        if let (Status::Bound, Some(regions)) = (r.status, &mut self.bound[key]) {
            regions.push(cube.clone());
        }
        // the dependencies are reached wherever this selection holds
        for dep in self.c.dependency_list(key, &r) {
            self.add(dep, cube.clone());
        }
    }

    fn mark_weak_members(&mut self) {
        let c = self.c;
        for &e in &c.weak {
            let b = &c.problem.bindings[e];
            let target = b.deps[0];
            let sets = self.bound[b.key].clone().unwrap_or_default();
            'cubes: for cube in &sets {
                if self.stopped {
                    return;
                }
                if eval(&b.tags, cube).0 != State::Satisfied {
                    continue;
                }
                let regions = self.bound_regions(target);
                for i in 0..regions {
                    match self.weak_region(target, cube, i) {
                        WeakRegion::Stopped => continue 'cubes,
                        WeakRegion::Disjoint => {}
                        WeakRegion::Joint(_) => {
                            self.v.used[e] = true;
                            break 'cubes;
                        }
                    }
                }
            }
        }
    }

    fn bound_regions(&self, target: usize) -> usize {
        self.bound[target].as_ref().map_or(0, Vec::len)
    }

    /// Intersects a path to the set (including the element's tags) with the `index`th
    /// independent path that binds the target. Each attempt counts against the budget.
    fn weak_region(&mut self, target: usize, cube: &[Option<usize>], index: usize) -> WeakRegion {
        if !self.spend() {
            return WeakRegion::Stopped;
        }
        let bound = &self.bound[target]
            .as_ref()
            .expect("invariant: the target of a weak element records its bound regions")[index];
        let mut joint = cube.to_vec();
        for (axis, &ch) in bound.iter().enumerate() {
            let Some(ch) = ch else {
                continue;
            };
            if joint[axis].is_some_and(|j| j != ch) {
                return WeakRegion::Disjoint;
            }
            joint[axis] = Some(ch);
        }
        if self.permitted(&joint).is_some() {
            WeakRegion::Joint(joint)
        } else {
            WeakRegion::Disjoint
        }
    }

    // ---- cycles ----

    /// The strongly connected components of the union of all possible dependency edges among the
    /// reached keys, as a component number per key, and whether a component can hold a cycle.
    fn components(&self) -> (Vec<Option<usize>>, Vec<bool>) {
        let n = self.c.problem.keys;
        let mut comp: Vec<Option<usize>> = vec![None; n];
        let mut cyclic: Vec<bool> = Vec::new();
        let mut index: Vec<Option<usize>> = vec![None; n];
        let mut low = vec![0usize; n];
        let mut on_stack = vec![false; n];
        let mut stack: Vec<usize> = Vec::new();
        let mut next = 0usize;
        // a key, the position of its next successor and whether it depends on itself
        let mut frames: Vec<(usize, usize, bool)> = Vec::new();
        for start in 0..n {
            if self.reach[start].is_empty() || index[start].is_some() {
                continue;
            }
            index[start] = Some(next);
            low[start] = next;
            next += 1;
            stack.push(start);
            on_stack[start] = true;
            frames.push((start, 0, false));
            while let Some(top) = frames.last_mut() {
                let k = top.0;
                if top.1 < self.succ[k].len() {
                    let d = self.succ[k][top.1];
                    top.1 += 1;
                    if self.reach[d].is_empty() {
                        continue;
                    }
                    if d == k {
                        top.2 = true;
                    } else if let Some(at) = index[d] {
                        if on_stack[d] {
                            low[k] = low[k].min(at);
                        }
                    } else {
                        index[d] = Some(next);
                        low[d] = next;
                        next += 1;
                        stack.push(d);
                        on_stack[d] = true;
                        frames.push((d, 0, false));
                    }
                    continue;
                }
                let self_loop = top.2;
                frames.pop();
                if Some(low[k]) == index[k] {
                    let id = cyclic.len();
                    let mut size = 0;
                    loop {
                        let member = stack
                            .pop()
                            .expect("invariant: a component's root is on the stack");
                        on_stack[member] = false;
                        comp[member] = Some(id);
                        size += 1;
                        if member == k {
                            break;
                        }
                    }
                    cyclic.push(size > 1 || self_loop);
                }
                if let Some(parent) = frames.last() {
                    low[parent.0] = low[parent.0].min(low[k]);
                }
            }
        }
        (comp, cyclic)
    }

    /// Searches the components that can hold a cycle for one that some permitted complete
    /// activation realises.
    ///
    /// It walks depth-first from every key of such a component under every partial activation
    /// that reaches the key, refining the activation as `examine` does. A key that is met again on
    /// the current path closes a cycle under the activation at hand. A key whose walk under a
    /// partial activation is finished is not walked again under anything that this one subsumes:
    /// as in a depth-first search of a single graph, every cycle through it was met while it was on
    /// the path.
    fn cycles(&mut self) {
        let (comp, cyclic) = self.components();
        let n = self.c.problem.keys;
        let mut search = CycleSearch {
            comp,
            done: vec![Vec::new(); n],
            on_path: vec![false; n],
            path: Vec::new(),
            walks: Vec::new(),
        };
        for k in 0..n {
            if self.stopped {
                break;
            }
            match search.comp[k] {
                Some(id) if cyclic[id] => {}
                _ => continue,
            }
            let cubes: Vec<Activation> = self.reach[k].iter().map(|e| e.cube.clone()).collect();
            for cube in cubes {
                self.enter_walk(&mut search, k, cube);
                self.finish_walks(&mut search);
            }
        }
    }

    fn enter_walk(&mut self, s: &mut CycleSearch, key: usize, cube: Activation) {
        if s.done[key].iter().any(|c| subsumes(c, &cube)) {
            return;
        }
        if s.on_path[key] {
            let example = self.permitted(&cube);
            let start = s.path.iter().position(|&k| k == key);
            if let (Some(example), Some(i)) = (example, start) {
                let issue = cycle_issue(&s.path[i..]);
                self.report(Finding {
                    issue,
                    cube,
                    example,
                    regions: 0,
                });
            }
            return;
        }
        if self.covers(&cube) || !self.spend() {
            return;
        }
        let c = self.c;
        let r = c.resolve(key, &cube, true);
        if let Some(axis) = r.split {
            s.walks.push(Walk::Split {
                key,
                cube,
                axis,
                next: 0,
            });
            return;
        }
        s.on_path[key] = true;
        s.path.push(key);
        let comp = &s.comp;
        let mut deps = Vec::new();
        c.dependencies(key, &r, |dep| {
            if comp[dep] == comp[key] {
                deps.push(dep);
            }
        });
        let weak = r
            .weak
            .iter()
            .map(|&e| c.problem.bindings[e].deps[0])
            .filter(|&target| comp[target] == comp[key])
            .collect();
        s.walks.push(Walk::Key {
            key,
            cube,
            deps,
            next_dep: 0,
            weak,
            next_weak: 0,
            next_bound: 0,
        });
    }

    fn finish_walks(&mut self, s: &mut CycleSearch) {
        while let Some(top) = s.walks.last_mut() {
            match top {
                Walk::Split {
                    key,
                    cube,
                    axis,
                    next,
                } => {
                    if *next < self.c.problem.axes[*axis] {
                        let refined = with(cube, *axis, *next);
                        *next += 1;
                        let key = *key;
                        self.enter_walk(s, key, refined);
                    } else {
                        s.walks.pop();
                    }
                }
                Walk::Key {
                    key,
                    cube,
                    deps,
                    next_dep,
                    weak,
                    next_weak,
                    next_bound,
                } => {
                    if *next_dep < deps.len() {
                        let dep = deps[*next_dep];
                        *next_dep += 1;
                        let cube = cube.clone();
                        self.enter_walk(s, dep, cube);
                    } else if *next_weak < weak.len() {
                        let target = weak[*next_weak];
                        if *next_bound >= self.bound_regions(target) {
                            *next_weak += 1;
                            *next_bound = 0;
                            continue;
                        }
                        let index = *next_bound;
                        *next_bound += 1;
                        let cube = cube.clone();
                        match self.weak_region(target, &cube, index) {
                            WeakRegion::Stopped => {
                                if let Some(Walk::Key {
                                    next_weak,
                                    next_bound,
                                    ..
                                }) = s.walks.last_mut()
                                {
                                    *next_weak += 1;
                                    *next_bound = 0;
                                }
                            }
                            WeakRegion::Disjoint => {}
                            WeakRegion::Joint(joint) => self.enter_walk(s, target, joint),
                        }
                    } else {
                        let key = *key;
                        let Some(Walk::Key { cube, .. }) = s.walks.pop() else {
                            unreachable!("invariant: the finished walk is the top of the stack");
                        };
                        s.path.pop();
                        s.on_path[key] = false;
                        if !self.stopped {
                            s.done[key].push(cube);
                        }
                    }
                }
            }
        }
    }
}

/// The outcome of intersecting a region with one where a strong path binds a weak target.
enum WeakRegion {
    /// The budget is exhausted.
    Stopped,
    /// The two regions have no permitted completion in common.
    Disjoint,
    /// Their intersection, which has a permitted completion.
    Joint(Activation),
}

/// The state of the cycle search.
struct CycleSearch {
    comp: Vec<Option<usize>>,
    /// Per key, the partial activations under which its walk is finished.
    done: Vec<Vec<Activation>>,
    on_path: Vec<bool>,
    path: Vec<usize>,
    walks: Vec<Walk>,
}

/// Describes a cycle with its smallest key first, so that one cycle found from different keys is
/// one issue.
fn cycle_issue(keys: &[usize]) -> Issue {
    let start = (0..keys.len())
        .min_by_key(|&i| keys[i])
        .expect("invariant: a cycle has at least one key");
    let mut rotated = Vec::with_capacity(keys.len());
    rotated.extend_from_slice(&keys[start..]);
    rotated.extend_from_slice(&keys[..start]);
    Issue {
        kind: IssueKind::Cycle,
        key: rotated[0],
        bindings: Vec::new(),
        axis: None,
        cycle: rotated,
    }
}
