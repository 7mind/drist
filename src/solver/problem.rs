//! The problem: axes, keys and bindings as indices, its validation and the evaluation of tags.

use std::fmt;

/// One choice on one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Point {
    /// The index of the axis.
    pub axis: usize,
    /// The index of the choice among the choices of the axis.
    pub choice: usize,
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.axis, self.choice)
    }
}

/// A choice or none for every axis of a problem.
pub type Activation = Vec<Option<usize>>;

/// Reports whether every axis of the activation has a choice.
#[cfg(test)]
pub fn complete(activation: &[Option<usize>]) -> bool {
    activation.iter().all(Option::is_some)
}

/// The activation with one more choice.
pub(crate) fn with(activation: &[Option<usize>], axis: usize, choice: usize) -> Activation {
    let mut out = activation.to_vec();
    out[axis] = Some(choice);
    out
}

/// What a binding does to its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Provides the value of the key.
    Define,
    /// Transforms the value that a `Define` binding of the same key provided.
    Mutate,
    /// Adds one element to a set key.
    Element,
    /// Adds its sole dependency to a set key only where that dependency is bound independently.
    WeakElement,
}

/// One alternative for a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// The key the binding is for; for an element, the set key.
    pub key: usize,
    /// What the binding does to its key.
    pub kind: Kind,
    /// A conjunction of axis points, at most one per axis.
    pub tags: Vec<Point>,
    /// The keys the binding needs. A mutator does not list its own key; a weak element lists
    /// exactly the key it refers to.
    pub deps: Vec<usize>,
}

/// A module as the solver sees it. Every per-key vector has `keys` elements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The number of choices of every axis.
    pub axes: Vec<usize>,
    /// The number of keys.
    pub keys: usize,
    /// The bindings in declaration order; mutators and set elements are applied in this order.
    pub bindings: Vec<Binding>,
    /// Marks set keys: such a key is always bound, to the elements that are active.
    pub is_set: Vec<bool>,
    /// Marks keys that the outside supplies when no binding does.
    pub provided: Vec<bool>,
    /// For a key without a selectable binding, the key that stands in for it. It is how a nested
    /// scope uses its parent.
    pub fallback: Vec<Option<usize>>,
    /// The keys that are planned.
    pub roots: Vec<usize>,
}

/// One reason why a problem, an activation or the options of a verification are refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Defect {
    /// A per-key vector does not have one element per key.
    PerKeyLength {
        /// The number of keys.
        keys: usize,
        /// The length of `is_set`.
        is_set: usize,
        /// The length of `provided`.
        provided: usize,
        /// The length of `fallback`.
        fallback: usize,
    },
    /// An axis has no choices.
    AxisWithoutChoices {
        /// The axis.
        axis: usize,
    },
    /// A fallback is not a key or is the key itself.
    InvalidFallback {
        /// The key whose fallback it is.
        key: usize,
        /// The fallback.
        fallback: usize,
    },
    /// A root is not a key.
    InvalidRoot {
        /// The root.
        root: usize,
    },
    /// A binding is for something that is not a key.
    InvalidBindingKey {
        /// The binding.
        binding: usize,
        /// Its key.
        key: usize,
    },
    /// A tag names an axis or a choice that does not exist.
    InvalidTag {
        /// The binding.
        binding: usize,
        /// The tag.
        tag: Point,
    },
    /// A binding has two tags on one axis.
    TwoTagsOnAxis {
        /// The binding.
        binding: usize,
        /// The axis.
        axis: usize,
    },
    /// A binding depends on something that is not a key.
    InvalidDependency {
        /// The binding.
        binding: usize,
        /// The dependency.
        key: usize,
    },
    /// A `Define` binding is for a set key.
    DefinitionOfSet {
        /// The binding.
        binding: usize,
        /// The set key.
        key: usize,
    },
    /// A `Mutate` binding is for a set key.
    MutatorOfSet {
        /// The binding.
        binding: usize,
        /// The set key.
        key: usize,
    },
    /// An element is for a key that is not a set.
    ElementOfNonSet {
        /// The binding.
        binding: usize,
        /// The key.
        key: usize,
    },
    /// A weak element does not have exactly one dependency.
    WeakElementTarget {
        /// The binding.
        binding: usize,
    },
    /// An activation does not have one entry per axis.
    ActivationLength {
        /// The number of entries of the activation.
        activation: usize,
        /// The number of axes of the problem.
        axes: usize,
    },
    /// An activation gives an axis a choice that does not exist.
    InvalidChoice {
        /// The axis.
        axis: usize,
        /// The choice.
        choice: usize,
    },
    /// An exclusion has no points and would forbid every activation.
    EmptyExclusion {
        /// The index of the exclusion.
        exclusion: usize,
    },
    /// An exclusion names an axis or a choice that does not exist.
    InvalidExclusionPoint {
        /// The index of the exclusion.
        exclusion: usize,
        /// The point.
        point: Point,
    },
    /// An exclusion has two points on one axis.
    TwoExclusionPointsOnAxis {
        /// The index of the exclusion.
        exclusion: usize,
        /// The axis.
        axis: usize,
    },
}

impl fmt::Display for Defect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Defect::PerKeyLength {
                keys,
                is_set,
                provided,
                fallback,
            } => write!(
                f,
                "per-key vectors must have length {keys}: is_set {is_set}, provided {provided}, fallback {fallback}"
            ),
            Defect::AxisWithoutChoices { axis } => write!(f, "axis {axis} has no choices"),
            Defect::InvalidFallback { key, fallback } => {
                write!(f, "key {key} has an invalid fallback {fallback}")
            }
            Defect::InvalidRoot { root } => write!(f, "root {root} is not a key"),
            Defect::InvalidBindingKey { binding, key } => {
                write!(f, "binding {binding} has an invalid key {key}")
            }
            Defect::InvalidTag { binding, tag } => {
                write!(f, "binding {binding} has an invalid tag {tag}")
            }
            Defect::TwoTagsOnAxis { binding, axis } => {
                write!(f, "binding {binding} has two tags on axis {axis}")
            }
            Defect::InvalidDependency { binding, key } => {
                write!(f, "binding {binding} depends on an invalid key {key}")
            }
            Defect::DefinitionOfSet { binding, key } => {
                write!(f, "binding {binding} defines the set key {key}")
            }
            Defect::MutatorOfSet { binding, key } => {
                write!(f, "binding {binding} mutates the set key {key}")
            }
            Defect::ElementOfNonSet { binding, key } => write!(
                f,
                "binding {binding} is an element of key {key}, which is not a set"
            ),
            Defect::WeakElementTarget { binding } => {
                write!(f, "weak element {binding} must refer to exactly one key")
            }
            Defect::ActivationLength { activation, axes } => write!(
                f,
                "activation has {activation} axes, the problem has {axes}"
            ),
            Defect::InvalidChoice { axis, choice } => {
                write!(
                    f,
                    "activation sets axis {axis} to an invalid choice {choice}"
                )
            }
            Defect::EmptyExclusion { exclusion } => write!(
                f,
                "exclusion {exclusion} is empty: it would forbid every activation"
            ),
            Defect::InvalidExclusionPoint { exclusion, point } => {
                write!(f, "exclusion {exclusion} has an invalid point {point}")
            }
            Defect::TwoExclusionPointsOnAxis { exclusion, axis } => {
                write!(f, "exclusion {exclusion} has two points on axis {axis}")
            }
        }
    }
}

/// The refusal of a problem, an activation or the options of a verification, with every defect
/// that was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemError {
    defects: Vec<Defect>,
}

impl ProblemError {
    pub(crate) fn new(defects: Vec<Defect>) -> ProblemError {
        assert!(
            !defects.is_empty(),
            "invariant: a refusal names at least one defect"
        );
        ProblemError { defects }
    }

    /// The defects, in the order in which they were found; never empty.
    #[cfg(test)]
    pub fn defects(&self) -> &[Defect] {
        &self.defects
    }
}

impl fmt::Display for ProblemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, defect) in self.defects.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{defect}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ProblemError {}

/// A validated problem with its bindings indexed by key. It is immutable.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub(crate) problem: Problem,
    pub(crate) defs: Vec<Vec<usize>>,
    pub(crate) muts: Vec<Vec<usize>>,
    pub(crate) elems: Vec<Vec<usize>>,
    /// The weak element bindings, in declaration order.
    pub(crate) weak: Vec<usize>,
}

impl Compiled {
    /// Validates a problem and indexes it. The error lists every defect, not only the first.
    pub fn new(problem: Problem) -> Result<Compiled, ProblemError> {
        let p = &problem;
        if p.is_set.len() != p.keys || p.provided.len() != p.keys || p.fallback.len() != p.keys {
            return Err(ProblemError::new(vec![Defect::PerKeyLength {
                keys: p.keys,
                is_set: p.is_set.len(),
                provided: p.provided.len(),
                fallback: p.fallback.len(),
            }]));
        }
        let mut defects = Vec::new();
        let is_key = |k: usize| k < p.keys;
        for (axis, &n) in p.axes.iter().enumerate() {
            if n == 0 {
                defects.push(Defect::AxisWithoutChoices { axis });
            }
        }
        for (key, fallback) in p.fallback.iter().enumerate() {
            if let Some(f) = fallback.filter(|&f| !is_key(f) || f == key) {
                defects.push(Defect::InvalidFallback { key, fallback: f });
            }
        }
        for &root in &p.roots {
            if !is_key(root) {
                defects.push(Defect::InvalidRoot { root });
            }
        }
        let mut defs = vec![Vec::new(); p.keys];
        let mut muts = vec![Vec::new(); p.keys];
        let mut elems = vec![Vec::new(); p.keys];
        let mut weak = Vec::new();
        let mut seen = vec![false; p.axes.len()];
        for (i, b) in p.bindings.iter().enumerate() {
            if !is_key(b.key) {
                defects.push(Defect::InvalidBindingKey {
                    binding: i,
                    key: b.key,
                });
                continue;
            }
            seen.iter_mut().for_each(|s| *s = false);
            for &t in &b.tags {
                if t.axis >= p.axes.len() || t.choice >= p.axes[t.axis] {
                    defects.push(Defect::InvalidTag { binding: i, tag: t });
                } else if seen[t.axis] {
                    defects.push(Defect::TwoTagsOnAxis {
                        binding: i,
                        axis: t.axis,
                    });
                }
                if t.axis < seen.len() {
                    seen[t.axis] = true;
                }
            }
            for &d in &b.deps {
                if !is_key(d) {
                    defects.push(Defect::InvalidDependency { binding: i, key: d });
                }
            }
            match b.kind {
                Kind::Define => {
                    if p.is_set[b.key] {
                        defects.push(Defect::DefinitionOfSet {
                            binding: i,
                            key: b.key,
                        });
                    }
                    defs[b.key].push(i);
                }
                Kind::Mutate => {
                    if p.is_set[b.key] {
                        defects.push(Defect::MutatorOfSet {
                            binding: i,
                            key: b.key,
                        });
                    }
                    muts[b.key].push(i);
                }
                Kind::Element | Kind::WeakElement => {
                    if b.kind == Kind::WeakElement {
                        weak.push(i);
                        if b.deps.len() != 1 {
                            defects.push(Defect::WeakElementTarget { binding: i });
                        }
                    }
                    if !p.is_set[b.key] {
                        defects.push(Defect::ElementOfNonSet {
                            binding: i,
                            key: b.key,
                        });
                    }
                    elems[b.key].push(i);
                }
            }
        }
        if !defects.is_empty() {
            return Err(ProblemError::new(defects));
        }
        Ok(Compiled {
            problem,
            defs,
            muts,
            elems,
            weak,
        })
    }

    /// The problem the receiver was compiled from.
    pub fn problem(&self) -> &Problem {
        &self.problem
    }

    pub(crate) fn check_activation(
        &self,
        activation: &[Option<usize>],
    ) -> Result<(), ProblemError> {
        let axes = &self.problem.axes;
        if activation.len() != axes.len() {
            return Err(ProblemError::new(vec![Defect::ActivationLength {
                activation: activation.len(),
                axes: axes.len(),
            }]));
        }
        for (axis, choice) in activation.iter().enumerate() {
            if let Some(c) = choice.filter(|&c| c >= axes[axis]) {
                return Err(ProblemError::new(vec![Defect::InvalidChoice {
                    axis,
                    choice: c,
                }]));
            }
        }
        Ok(())
    }

    /// Checks that a conjunction of points names existing axes and choices, at most one per axis.
    pub(crate) fn check_exclusion(&self, exclusion: usize, points: &[Point]) -> Option<Defect> {
        if points.is_empty() {
            return Some(Defect::EmptyExclusion { exclusion });
        }
        let axes = &self.problem.axes;
        let mut seen = vec![false; axes.len()];
        for &point in points {
            if point.axis >= axes.len() || point.choice >= axes[point.axis] {
                return Some(Defect::InvalidExclusionPoint { exclusion, point });
            }
            if seen[point.axis] {
                return Some(Defect::TwoExclusionPointsOnAxis {
                    exclusion,
                    axis: point.axis,
                });
            }
            seen[point.axis] = true;
        }
        None
    }
}

/// The state of a conjunction of points under an activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// Every point is chosen.
    Satisfied,
    /// The axis of some point has another choice.
    Contradicted,
    /// Nothing contradicts, but the axis of some point has no choice.
    Undetermined,
}

/// The state of `tags` under `activation` and, when it is undetermined, the first axis of the
/// tags that has no choice.
///
/// Precondition: the axis of every point is an index into `activation`.
pub fn eval(tags: &[Point], activation: &[Option<usize>]) -> (State, Option<usize>) {
    let mut state = State::Satisfied;
    let mut unset = None;
    for t in tags {
        match activation[t.axis] {
            Some(choice) if choice == t.choice => {}
            None => {
                if state == State::Satisfied {
                    state = State::Undetermined;
                    unset = Some(t.axis);
                }
            }
            Some(_) => return (State::Contradicted, None),
        }
    }
    (state, unset)
}

/// Reports `a ⊊ b` for tag sets with at most one point per axis.
pub(crate) fn strict_subset(a: &[Point], b: &[Point]) -> bool {
    a.len() < b.len() && a.iter().all(|x| b.contains(x))
}
