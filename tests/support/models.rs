//! Small synthetic modules by name, as the recorded answers of Scala distage describe them and as
//! a random generator draws them, turned into modules of named strings.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drist::{
    Activation, Axis, AxisInfo, Binding, Choice, DIKey, Functoid, IntoBindings, Module, Set, make,
    many, modify,
};

/// The names of the axes a model may have.
const AXIS_NAMES: [&str; 4] = ["x0", "x1", "x2", "x3"];

/// The lists of choices an axis of a model may have: every non-empty subset of three choices,
/// sorted. A model declares exactly the choices its bindings mention.
const CHOICE_LISTS: [&[&str]; 7] = [
    &["v0"],
    &["v1"],
    &["v2"],
    &["v0", "v1"],
    &["v0", "v2"],
    &["v1", "v2"],
    &["v0", "v1", "v2"],
];

/// The axis `AXIS_NAMES[A]` with the choices `CHOICE_LISTS[C]`: axes are types, so every
/// combination that a model may need is one.
#[derive(Clone, Copy)]
pub struct ModelAxis<const A: usize, const C: usize>(usize);

impl<const A: usize, const C: usize> Axis for ModelAxis<A, C> {
    const NAME: &'static str = AXIS_NAMES[A];
    const CHOICES: &'static [&'static str] = CHOICE_LISTS[C];
    fn index(self) -> usize {
        self.0
    }
}

macro_rules! axis_table {
    ($axis:expr, $list:expr; $($a:literal => [$($c:literal),*]),*) => {
        match ($axis, $list) {
            $($(($a, $c) => AxisInfo::of::<ModelAxis<$a, $c>>(),)*)*
            (axis, list) => panic!("a model has the axis {axis} with the choice list {list}, which no type stands for"),
        }
    };
}

/// The axis of the given name with the given sorted choices.
pub fn model_axis(name: &str, choices: &[String]) -> AxisInfo {
    let axis = AXIS_NAMES
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("a model axis is named {name}, which no type stands for"));
    let list = CHOICE_LISTS
        .iter()
        .position(|l| l.iter().copied().eq(choices.iter().map(String::as_str)))
        .unwrap_or_else(|| {
            panic!("the axis {name} has the choices {choices:?}, which no type stands for")
        });
    axis_table!(axis, list;
        0 => [0, 1, 2, 3, 4, 5, 6],
        1 => [0, 1, 2, 3, 4, 5, 6],
        2 => [0, 1, 2, 3, 4, 5, 6],
        3 => [0, 1, 2, 3, 4, 5, 6])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindKind {
    Plain,
    Mutator,
    Element,
}

#[derive(Clone, Debug)]
pub struct Bind {
    pub id: String,
    pub kind: BindKind,
    /// The key it binds; for an element, the key of the set.
    pub key: String,
    /// (axis, choice)
    pub tags: Vec<(String, String)>,
    pub deps: Vec<String>,
    /// For an element that is the component of another key: that key, and whether the element
    /// is weak.
    pub reference: Option<(String, bool)>,
}

/// A partial assignment of axes, by name.
pub type NamedActivation = BTreeMap<String, String>;

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub id: String,
    /// Every axis with its sorted choices: those the bindings mention.
    pub axes: BTreeMap<String, Vec<String>>,
    pub sets: Vec<String>,
    pub binds: Vec<Bind>,
    pub roots: Vec<String>,
}

impl Model {
    fn add(&mut self, bind: Bind) {
        for (axis, value) in &bind.tags {
            let choices = self.axes.entry(axis.clone()).or_default();
            if !choices.contains(value) {
                choices.push(value.clone());
                choices.sort();
            }
        }
        self.binds.push(bind);
    }

    /// Every complete assignment of the axes of the model.
    pub fn complete_activations(&self) -> Vec<NamedActivation> {
        let mut out = vec![NamedActivation::new()];
        for (axis, choices) in &self.axes {
            let mut next = Vec::new();
            for activation in &out {
                for choice in choices {
                    let mut more = activation.clone();
                    more.insert(axis.clone(), choice.clone());
                    next.push(more);
                }
            }
            out = next;
        }
        out
    }

    /// The model in the notation of the corpus, for messages.
    pub fn protocol(&self) -> String {
        let mut out = format!("MODEL {}\n", self.id);
        for set in &self.sets {
            out.push_str(&format!("SET {set}\n"));
        }
        for b in &self.binds {
            let tags: Vec<String> = b.tags.iter().map(|(a, v)| format!("{a}:{v}")).collect();
            let kind = match &b.reference {
                None => format!("{:?}", b.kind),
                Some((target, weak)) => format!("{} {target}", if *weak { "WEAK" } else { "REF" }),
            };
            out.push_str(&format!(
                "{kind} {} {} {} {}\n",
                b.id,
                b.key,
                if tags.is_empty() {
                    "-".to_string()
                } else {
                    tags.join(",")
                },
                if b.deps.is_empty() {
                    "-".to_string()
                } else {
                    b.deps.join(",")
                }
            ));
        }
        out.push_str(&format!("ROOTS {}\n", self.roots.join(",")));
        out
    }
}

/// A model turned into a module of named strings: every key is a `String`, or a `Set<String>`
/// for a set, named after the key of the model.
pub struct Built {
    pub module: Module,
    /// The binding of the module behind every binding of the model, with its id and the name the
    /// oracle gives it: its id, or `ref:<key>` or `weak:<key>` for an element that refers to
    /// another key.
    pub ids: Vec<(Binding, String, String)>,
    pub axes: BTreeMap<String, AxisInfo>,
    /// How often a constructor or a modification ran.
    pub calls: Arc<AtomicUsize>,
    sets: BTreeSet<String>,
}

impl Built {
    pub fn key(&self, name: &str) -> DIKey {
        if self.sets.contains(name) {
            DIKey::named::<Set<String>>(name)
        } else {
            DIKey::named::<String>(name)
        }
    }

    pub fn keys(&self, names: &[String]) -> Vec<DIKey> {
        names.iter().map(|n| self.key(n)).collect()
    }

    /// The choices of a named activation; an axis that the model does not have cannot change a
    /// plan and is left out.
    pub fn activation(&self, activation: &NamedActivation) -> Activation {
        let choices: Vec<Choice> = activation
            .iter()
            .filter_map(|(axis, value)| self.axes.get(axis).map(|info| (info, value)))
            .map(|(info, value)| {
                info.choice(value)
                    .unwrap_or_else(|| panic!("{value} is not a choice of {}", info.name()))
            })
            .collect();
        Activation::of(choices)
    }

    /// The id of a binding of the module.
    pub fn id(&self, binding: &Binding) -> Option<&str> {
        self.ids
            .iter()
            .find(|(b, _, _)| b == binding)
            .map(|(_, id, _)| id.as_str())
    }

    /// The name that the oracle gives a binding of the module.
    pub fn oracle_name(&self, binding: &Binding) -> Option<&str> {
        self.ids
            .iter()
            .find(|(b, _, _)| b == binding)
            .map(|(_, _, name)| name.as_str())
    }

    fn depend<R: 'static>(&self, mut functoid: Functoid<R>, deps: &[String]) -> Functoid<R> {
        for dep in deps {
            functoid = if self.sets.contains(dep) {
                functoid.add_dependency_named::<Set<String>>(dep.as_str())
            } else {
                functoid.add_dependency_named::<String>(dep.as_str())
            };
        }
        functoid
    }
}

/// Builds the module of a model. Every constructor counts its calls.
pub fn build(model: &Model) -> Built {
    let mut built = Built {
        module: Module::new(),
        ids: Vec::new(),
        axes: model
            .axes
            .iter()
            .map(|(name, choices)| (name.clone(), model_axis(name, choices)))
            .collect(),
        calls: Arc::new(AtomicUsize::new(0)),
        sets: model.sets.iter().cloned().collect(),
    };
    let mut module = Module::new();
    for set in &model.sets {
        module = module.with(many::<String>().named(set.as_str()));
    }
    for b in &model.binds {
        let tags: Vec<Choice> = b
            .tags
            .iter()
            .map(|(axis, value)| {
                built.axes[axis]
                    .choice(value)
                    .expect("the axes of a model have the choices its bindings mention")
            })
            .collect();
        let (calls, id) = (Arc::clone(&built.calls), b.id.clone());
        let made = Functoid::of(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            id.clone()
        });
        let made = built.depend(made, &b.deps);
        let (bindings, at) = match b.kind {
            BindKind::Plain => (
                make::<String>()
                    .named(b.key.as_str())
                    .tagged(tags)
                    .from(made)
                    .into_bindings(),
                0,
            ),
            BindKind::Mutator => {
                let calls = Arc::clone(&built.calls);
                let modified = Functoid::of(move |s: &String| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    s.clone()
                });
                let modified = built.depend(modified, &b.deps);
                (
                    modify::<String>()
                        .named(b.key.as_str())
                        .tagged(tags)
                        .by(modified)
                        .into_bindings(),
                    0,
                )
            }
            BindKind::Element => {
                let set = many::<String>().named(b.key.as_str());
                let set = match &b.reference {
                    None => set.add(made),
                    Some((target, false)) => set.add_ref_named::<String, _>(target.as_str()),
                    Some((target, true)) => set.weak_named::<String, _>(target.as_str()),
                };
                (set.tagged(tags).into_bindings(), 1)
            }
        };
        // an element that refers to another key is known by what it refers to
        let oracle_name = match &b.reference {
            None => b.id.clone(),
            Some((target, false)) => format!("ref:{target}"),
            Some((target, true)) => format!("weak:{target}"),
        };
        built
            .ids
            .push((bindings[at].clone(), b.id.clone(), oracle_name));
        module = module.with(bindings);
    }
    built.module = module;
    built
}

// ---- the recorded answers of Scala distage ----

/// One recorded answer of the upstream planner.
pub struct Case {
    pub model: usize,
    pub activation: NamedActivation,
    /// "ERR" or the "OK calls=... sets=... imports=..." line.
    pub upstream: String,
}

pub struct Corpus {
    pub models: Vec<Model>,
    pub cases: Vec<Case>,
}

fn list(text: &str) -> Vec<String> {
    if text == "-" {
        Vec::new()
    } else {
        text.split(',').map(str::to_string).collect()
    }
}

fn points(text: &str) -> Vec<(String, String)> {
    list(text)
        .into_iter()
        .map(|p| {
            let (axis, value) = p
                .split_once(':')
                .unwrap_or_else(|| panic!("{p:?} is not axis:choice"));
            (axis.to_string(), value.to_string())
        })
        .collect()
}

fn bad_line<T>(index: usize, line: &str) -> T {
    panic!("corpus line {}: {line:?}", index + 1)
}

/// Reads a corpus: comment lines, then "== INPUT" with the models and their activations, then
/// "== OUTPUT" with the answers.
pub fn parse_corpus(text: &str) -> Corpus {
    let mut models: Vec<Model> = Vec::new();
    let mut pending: Vec<(usize, String, NamedActivation)> = Vec::new();
    let mut answers: BTreeMap<String, String> = BTreeMap::new();
    let mut section = "";
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("== ") {
            section = rest;
            continue;
        }
        let f: Vec<&str> = line.split(' ').collect();
        match (section, f[0], f.len()) {
            ("INPUT", "MODEL", 2) => models.push(Model {
                id: f[1].to_string(),
                ..Model::default()
            }),
            ("INPUT", kind, _) => {
                let model = models.last_mut().unwrap_or_else(|| bad_line(index, line));
                match (kind, f.len()) {
                    ("SET", 2) => model.sets.push(f[1].to_string()),
                    ("BIND" | "MUT", 5) => model.add(Bind {
                        id: f[1].to_string(),
                        kind: if kind == "MUT" {
                            BindKind::Mutator
                        } else {
                            BindKind::Plain
                        },
                        key: f[2].to_string(),
                        tags: points(f[3]),
                        deps: list(f[4]),
                        reference: None,
                    }),
                    ("SETEL", 6) if f[1] == f[2] => model.add(Bind {
                        id: f[1].to_string(),
                        kind: BindKind::Element,
                        key: f[3].to_string(),
                        tags: points(f[4]),
                        deps: list(f[5]),
                        reference: None,
                    }),
                    // the component of another key, weak or not, as an element
                    ("REF" | "WEAK", 5) => model.add(Bind {
                        id: f[1].to_string(),
                        kind: BindKind::Element,
                        key: f[3].to_string(),
                        tags: points(f[4]),
                        deps: Vec::new(),
                        reference: Some((f[2].to_string(), kind == "WEAK")),
                    }),
                    ("ROOTS", 2) => model.roots = list(f[1]),
                    ("ACT", 3) => {
                        let activation = points(f[2]).into_iter().collect();
                        pending.push((models.len() - 1, f[1].to_string(), activation));
                    }
                    ("VERIFY", 3) | ("END", 1) => {}
                    _ => bad_line(index, line),
                }
            }
            ("OUTPUT", "PLAN", _) => {
                let parts: Vec<&str> = line.splitn(4, ' ').collect();
                let answer = if parts[3].starts_with("ERR") {
                    "ERR".to_string()
                } else {
                    parts[3].to_string()
                };
                answers.insert(format!("{} {}", parts[1], parts[2]), answer);
            }
            ("OUTPUT", "VER", _) => {}
            _ => bad_line(index, line),
        }
    }
    let cases = pending
        .into_iter()
        .map(|(model, act, activation)| {
            let id = format!("{} {act}", models[model].id);
            let upstream = answers
                .get(&id)
                .unwrap_or_else(|| panic!("no answer for {id}"))
                .clone();
            Case {
                model,
                activation,
                upstream,
            }
        })
        .collect();
    Corpus { models, cases }
}

// ---- random models ----

/// A small deterministic generator of pseudo-random numbers (SplitMix64).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// True with the probability `p`.
    pub fn chance(&mut self, p: f64) -> bool {
        const RESOLUTION: u64 = 1 << 53;
        ((self.next_u64() >> 11) as f64 / RESOLUTION as f64) < p
    }
}

/// The shape of random models.
pub struct GenOptions {
    pub sets: bool,
    pub mutators: bool,
    pub max_keys: usize,
    pub max_axes: usize,
    /// Whether an element of a set may be the component of a later key, weak or not.
    pub references: bool,
}

/// A random acyclic model: keys `k<i>` or sets `s<i>`, each depending only on keys after it,
/// with tagged alternatives, set elements and modifications. The shape is that of the generator
/// of the Go port; the numbers are drawn by another generator.
pub fn generate(r: &mut Rng, id: &str, o: &GenOptions) -> Model {
    const MAX_EXTRA_CHOICES: usize = 2;
    let axes = 1 + r.below(o.max_axes);
    let pool: Vec<(String, usize)> = (0..axes)
        .map(|i| (format!("x{i}"), 2 + r.below(MAX_EXTRA_CHOICES)))
        .collect();
    let tags = |r: &mut Rng, p: f64| -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (axis, choices) in &pool {
            if r.chance(p) {
                out.push((axis.clone(), format!("v{}", r.below(*choices))));
            }
        }
        out
    };
    let keys = 2 + r.below(o.max_keys - 1);
    let is_set: Vec<bool> = (0..keys).map(|_| o.sets && r.chance(0.25)).collect();
    let name = |i: usize| {
        if is_set[i] {
            format!("s{i}")
        } else {
            format!("k{i}")
        }
    };
    let deps = |r: &mut Rng, i: usize| -> Vec<String> {
        ((i + 1)..keys)
            .filter(|_| r.chance(0.35))
            .map(name)
            .collect()
    };
    let mut model = Model {
        id: id.to_string(),
        ..Model::default()
    };
    let mut seq = 0;
    let mut next_id = |prefix: &str| {
        seq += 1;
        format!("{prefix}{seq}")
    };
    for (i, &set) in is_set.iter().enumerate() {
        if set {
            model.sets.push(name(i));
            let mut drawn = 0;
            // the bound is drawn anew before every iteration, as in the generator of the Go port
            while drawn < r.below(4) {
                drawn += 1;
                let targets: Vec<usize> = ((i + 1)..keys).filter(|&j| !is_set[j]).collect();
                let reference = if o.references && !targets.is_empty() && r.chance(0.4) {
                    let target = name(targets[r.below(targets.len())]);
                    Some((target, r.chance(0.5)))
                } else {
                    None
                };
                let bind = Bind {
                    id: next_id("e"),
                    kind: BindKind::Element,
                    key: name(i),
                    tags: tags(r, 0.35),
                    deps: if reference.is_some() {
                        Vec::new()
                    } else {
                        deps(r, i)
                    },
                    reference,
                };
                model.add(bind);
            }
        } else if o.mutators && r.chance(0.25) {
            let bind = Bind {
                id: next_id("b"),
                kind: BindKind::Plain,
                key: name(i),
                tags: Vec::new(),
                deps: deps(r, i),
                reference: None,
            };
            model.add(bind);
            let mut drawn = 0;
            while drawn < r.below(3) {
                drawn += 1;
                let bind = Bind {
                    id: next_id("b"),
                    kind: BindKind::Plain,
                    key: name(i),
                    tags: tags(r, 0.45),
                    deps: deps(r, i),
                    reference: None,
                };
                model.add(bind);
            }
            let mut drawn = 0;
            while drawn < 1 + r.below(2) {
                drawn += 1;
                let bind = Bind {
                    id: next_id("m"),
                    kind: BindKind::Mutator,
                    key: name(i),
                    tags: tags(r, 0.3),
                    deps: deps(r, i),
                    reference: None,
                };
                model.add(bind);
            }
        } else {
            let mut drawn = 0;
            while drawn < r.below(5) {
                drawn += 1;
                let bind = Bind {
                    id: next_id("b"),
                    kind: BindKind::Plain,
                    key: name(i),
                    tags: tags(r, 0.45),
                    deps: deps(r, i),
                    reference: None,
                };
                model.add(bind);
            }
        }
    }
    model.roots = vec![name(0)];
    if keys > 2 && r.chance(0.3) {
        model.roots.push(name(1));
    }
    model
}
