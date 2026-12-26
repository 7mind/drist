//! Small synthetic modules by name, the line protocol in which the answers of Scala distage about
//! them were recorded, and their translation into problems of the solver.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use super::super::{Activation, Binding, Compiled, Kind, Point, Problem, Solution, State, Status};
use super::super::{IssueKind, eval};
use super::support::Rng;

/// One choice on one axis, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedPoint {
    pub axis: String,
    pub value: String,
}

impl NamedPoint {
    fn text(&self) -> String {
        format!("{}:{}", self.axis, self.value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindKind {
    Plain,
    Mutator,
    SetElement,
}

/// One binding of a model.
#[derive(Clone, Debug)]
pub struct Bind {
    pub id: String,
    pub kind: BindKind,
    /// The target key; for a set element, the key of the set.
    pub key: String,
    pub tags: Vec<NamedPoint>,
    pub deps: Vec<String>,
    /// For an element that is a weak reference, the key it refers to.
    pub weak: Option<String>,
    /// For an element that is the component of another key, that key; it is then the only
    /// dependency.
    pub reference: Option<String>,
}

/// A partial assignment of axes, by name.
pub type NamedActivation = BTreeMap<String, String>;

pub fn activation_text(a: &NamedActivation) -> String {
    if a.is_empty() {
        return "-".to_string();
    }
    let parts: Vec<String> = a.iter().map(|(ax, v)| format!("{ax}:{v}")).collect();
    parts.join(",")
}

/// A synthetic module with named keys, axes and bindings.
#[derive(Clone, Debug)]
pub struct Model {
    pub id: String,
    /// An axis and its sorted choices.
    pub axes: BTreeMap<String, Vec<String>>,
    pub sets: Vec<String>,
    pub binds: Vec<Bind>,
    pub roots: Vec<String>,
}

fn add_choice(axes: &mut BTreeMap<String, Vec<String>>, axis: &str, value: &str) {
    let choices = axes.entry(axis.to_string()).or_default();
    if !choices.iter().any(|c| c == value) {
        choices.push(value.to_string());
        choices.sort();
    }
}

impl Model {
    /// A model whose axes have exactly the choices its bindings mention.
    pub fn new(id: &str, roots: Vec<String>, sets: Vec<String>, binds: Vec<Bind>) -> Model {
        let mut axes = BTreeMap::new();
        for b in &binds {
            for t in &b.tags {
                add_choice(&mut axes, &t.axis, &t.value);
            }
        }
        Model {
            id: id.to_string(),
            axes,
            sets,
            binds,
            roots,
        }
    }

    /// Adds choices that no binding mentions.
    pub fn declare(&mut self, axis: &str, values: &[&str]) {
        for v in values {
            add_choice(&mut self.axes, axis, v);
        }
    }

    /// The assignments of the model's axes. With `partial`, an axis may also have no choice.
    pub fn activations(&self, partial: bool) -> Vec<NamedActivation> {
        let mut acts = vec![NamedActivation::new()];
        for (axis, values) in &self.axes {
            let mut next = Vec::new();
            for a in &acts {
                if partial {
                    next.push(a.clone());
                }
                for v in values {
                    let mut b = a.clone();
                    b.insert(axis.clone(), v.clone());
                    next.push(b);
                }
            }
            acts = next;
        }
        acts
    }

    /// The model in the line protocol, for messages.
    pub fn protocol(&self) -> String {
        let tags = |ts: &[NamedPoint]| {
            if ts.is_empty() {
                return "-".to_string();
            }
            let mut ps: Vec<String> = ts.iter().map(NamedPoint::text).collect();
            ps.sort();
            ps.join(",")
        };
        let list = |xs: &[String]| {
            if xs.is_empty() {
                "-".to_string()
            } else {
                xs.join(",")
            }
        };
        let mut out = format!("MODEL {}\n", self.id);
        for s in &self.sets {
            writeln!(out, "SET {s}").expect("writing to a string");
        }
        for b in &self.binds {
            let line = match (b.kind, &b.weak, &b.reference) {
                (BindKind::Plain, _, _) => {
                    format!(
                        "BIND {} {} {} {}",
                        b.id,
                        b.key,
                        tags(&b.tags),
                        list(&b.deps)
                    )
                }
                (BindKind::Mutator, _, _) => {
                    format!("MUT {} {} {} {}", b.id, b.key, tags(&b.tags), list(&b.deps))
                }
                (BindKind::SetElement, Some(w), _) => {
                    format!("WEAK {} {w} {} {}", b.id, b.key, tags(&b.tags))
                }
                (BindKind::SetElement, None, Some(r)) => {
                    format!("REF {} {r} {} {}", b.id, b.key, tags(&b.tags))
                }
                (BindKind::SetElement, None, None) => format!(
                    "SETEL {} {} {} {} {}",
                    b.id,
                    b.id,
                    b.key,
                    tags(&b.tags),
                    list(&b.deps)
                ),
            };
            writeln!(out, "{line}").expect("writing to a string");
        }
        writeln!(out, "ROOTS {}\nEND", list(&self.roots)).expect("writing to a string");
        out
    }

    /// The solver problem of the model. Keys that the model only mentions as dependencies or roots
    /// exist in the problem without bindings.
    pub fn translate(&self) -> Result<Translation, String> {
        let mut keys: Vec<String> = Vec::new();
        let mut key_index: HashMap<String, usize> = HashMap::new();
        let mut key = |name: &str| -> usize {
            if let Some(&i) = key_index.get(name) {
                return i;
            }
            keys.push(name.to_string());
            key_index.insert(name.to_string(), keys.len() - 1);
            keys.len() - 1
        };
        let mut axes = Vec::new();
        let mut axis_index = HashMap::new();
        let mut choices = Vec::new();
        let mut axis_sizes = Vec::new();
        for (axis, values) in &self.axes {
            axis_index.insert(axis.clone(), axes.len());
            axes.push(axis.clone());
            choices.push(
                values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (v.clone(), i))
                    .collect::<HashMap<_, _>>(),
            );
            axis_sizes.push(values.len());
        }
        let mut set_keys = Vec::new();
        for s in &self.sets {
            set_keys.push(key(s));
        }
        let mut bindings = Vec::new();
        for b in &self.binds {
            let target = key(&b.key);
            let mut tags = Vec::new();
            for t in &b.tags {
                let axis = *axis_index
                    .get(&t.axis)
                    .ok_or_else(|| format!("binding {}: unknown axis {}", b.id, t.axis))?;
                let choice = *choices[axis]
                    .get(&t.value)
                    .ok_or_else(|| format!("binding {}: unknown choice {}", b.id, t.text()))?;
                tags.push(Point { axis, choice });
            }
            let mut deps: Vec<usize> = b.deps.iter().map(|d| key(d)).collect();
            let kind = match b.kind {
                BindKind::Plain => Kind::Define,
                BindKind::Mutator => Kind::Mutate,
                BindKind::SetElement => match &b.weak {
                    Some(w) => {
                        deps.push(key(w));
                        Kind::WeakElement
                    }
                    None => Kind::Element,
                },
            };
            bindings.push(Binding {
                key: target,
                kind,
                tags,
                deps,
            });
        }
        let roots: Vec<usize> = self.roots.iter().map(|r| key(r)).collect();
        let n = keys.len();
        let problem = Problem {
            axes: axis_sizes,
            keys: n,
            bindings,
            is_set: (0..n).map(|k| set_keys.contains(&k)).collect(),
            provided: vec![false; n],
            fallback: vec![None; n],
            roots,
        };
        let compiled = Compiled::new(problem).map_err(|e| e.to_string())?;
        Ok(Translation {
            compiled,
            keys,
            key_index,
            axes,
            axis_index,
            choices,
        })
    }
}

/// The names of a model mapped to the indices of a solver problem.
pub struct Translation {
    pub compiled: Compiled,
    /// key index -> name
    pub keys: Vec<String>,
    pub key_index: HashMap<String, usize>,
    /// axis index -> name
    pub axes: Vec<String>,
    axis_index: HashMap<String, usize>,
    choices: Vec<HashMap<String, usize>>,
}

impl Translation {
    pub fn problem(&self) -> &Problem {
        self.compiled.problem()
    }

    pub fn key(&self, name: &str) -> usize {
        self.key_index[name]
    }

    /// The solver's form of a named activation. An axis that no binding mentions cannot influence
    /// the plan and is left out.
    pub fn activation(&self, a: &NamedActivation) -> Result<Activation, String> {
        let mut out = vec![None; self.axes.len()];
        for (axis, value) in a {
            let Some(&i) = self.axis_index.get(axis) else {
                continue;
            };
            let choice = *self.choices[i]
                .get(value)
                .ok_or_else(|| format!("unknown choice {axis}:{value}"))?;
            out[i] = Some(choice);
        }
        Ok(out)
    }
}

/// A solution printed the way the oracle prints an upstream plan, so the two can be compared as
/// strings. Upstream turns a reached key without a binding into an import and still returns a
/// plan; here that is a `Missing` issue. Every other issue corresponds to an upstream error.
pub fn upstream_view(m: &Model, t: &Translation, sol: &Solution) -> String {
    let mut missing = vec![false; t.keys.len()];
    for issue in &sol.issues {
        if issue.kind != IssueKind::Missing {
            return "ERR".to_string();
        }
        missing[issue.key] = true;
    }
    let mut calls = Vec::new();
    let mut sets = Vec::new();
    let mut imports = Vec::new();
    let mut names = t.keys.clone();
    names.sort();
    for name in names {
        let k = t.key(&name);
        if missing[k] {
            imports.push(name);
        } else if sol.status[k] != Status::Bound {
        } else if t.problem().is_set[k] {
            // an element with a provider is known by its id, a reference by what it refers to
            let mut ids: Vec<String> = sol.members[k]
                .iter()
                .map(|&e| {
                    let b = &m.binds[e];
                    match (&b.weak, &b.reference) {
                        (Some(w), _) => format!("weak:{w}"),
                        (None, Some(r)) => format!("ref:{r}"),
                        (None, None) => b.id.clone(),
                    }
                })
                .collect();
            ids.sort();
            sets.push(format!("{name}=[{}]", ids.join("+")));
        } else {
            let def = sol.def[k].expect("a bound key that is not a set has a definition");
            let mut ids = vec![m.binds[def].id.clone()];
            ids.extend(sol.mutators[k].iter().map(|&mu| m.binds[mu].id.clone()));
            ids.sort();
            calls.push(format!("{name}={}", ids.join("+")));
        }
    }
    sets.sort();
    format!(
        "OK calls={} sets={} imports={}",
        calls.join(";"),
        sets.join(";"),
        imports.join(",")
    )
}

/// Reports whether upstream refuses to plan because of a set element or a mutator anywhere in the
/// module whose axis has no choice. Upstream makes that check before it knows what the roots
/// reach; this port makes it for reached keys only.
pub fn upstream_module_wide_failure(m: &Model, t: &Translation, act: &[Option<usize>]) -> bool {
    m.binds.iter().enumerate().any(|(i, b)| {
        b.kind != BindKind::Plain
            && eval(&t.problem().bindings[i].tags, act).0 == State::Undetermined
    })
}

/// One recorded answer of the upstream planner.
pub struct Case {
    pub model: usize,
    pub act_id: String,
    pub activation: NamedActivation,
    /// "ERR" or the "OK calls=... sets=... imports=..." line.
    pub upstream: String,
}

/// A recorded run of the oracle.
pub struct Corpus {
    pub header: Vec<String>,
    pub models: Vec<Model>,
    pub cases: Vec<Case>,
}

fn parse_list(s: &str) -> Vec<String> {
    if s == "-" {
        Vec::new()
    } else {
        s.split(',').map(str::to_string).collect()
    }
}

fn parse_points(s: &str) -> Result<Vec<NamedPoint>, String> {
    parse_list(s)
        .into_iter()
        .map(|p| match p.split_once(':') {
            Some((axis, value)) => Ok(NamedPoint {
                axis: axis.to_string(),
                value: value.to_string(),
            }),
            None => Err(format!("bad point {p:?}")),
        })
        .collect()
}

/// Reads a corpus: comment lines, then "== INPUT" with the protocol text, then "== OUTPUT" with
/// the oracle's answers. Besides the lines of distage's corpus it reads `REF` and `WEAK`, set
/// elements that refer to another key.
pub fn parse_corpus(text: &str) -> Result<Corpus, String> {
    let mut header = Vec::new();
    let mut models: Vec<Model> = Vec::new();
    let mut pending: Vec<(usize, String, NamedActivation)> = Vec::new();
    let mut answers: HashMap<String, String> = HashMap::new();
    let mut current: Option<usize> = None;
    let mut section = "";
    for (index, line) in text.lines().enumerate() {
        let fail = |what: String| Err(format!("corpus line {}: {what}", index + 1));
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            header.push(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("== ") {
            section = rest;
            continue;
        }
        let f: Vec<&str> = line.split(' ').collect();
        match section {
            "INPUT" => {
                if f[0] == "MODEL" && f.len() == 2 {
                    models.push(Model::new(f[1], Vec::new(), Vec::new(), Vec::new()));
                    current = Some(models.len() - 1);
                    continue;
                }
                let Some(cur) = current else {
                    return fail(format!("{} outside a model", f[0]));
                };
                let model = &mut models[cur];
                let mut bind = None;
                match (f[0], f.len()) {
                    ("SET", 2) => model.sets.push(f[1].to_string()),
                    ("BIND" | "MUT", 5) => {
                        bind = Some(Bind {
                            id: f[1].to_string(),
                            kind: if f[0] == "MUT" {
                                BindKind::Mutator
                            } else {
                                BindKind::Plain
                            },
                            key: f[2].to_string(),
                            tags: parse_points(f[3])?,
                            deps: parse_list(f[4]),
                            weak: None,
                            reference: None,
                        })
                    }
                    ("SETEL", 6) => {
                        if f[2] != f[1] {
                            return fail(format!(
                                "element {} shares the implementation {}: not representable here",
                                f[1], f[2]
                            ));
                        }
                        bind = Some(Bind {
                            id: f[1].to_string(),
                            kind: BindKind::SetElement,
                            key: f[3].to_string(),
                            tags: parse_points(f[4])?,
                            deps: parse_list(f[5]),
                            weak: None,
                            reference: None,
                        })
                    }
                    // WEAK <id> <target> <set> <tags>: the component of the target, if something
                    // else needs it; REF <id> <target> <set> <tags>: the component of the target
                    ("WEAK" | "REF", 5) => {
                        let weak = f[0] == "WEAK";
                        bind = Some(Bind {
                            id: f[1].to_string(),
                            kind: BindKind::SetElement,
                            key: f[3].to_string(),
                            tags: parse_points(f[4])?,
                            deps: if weak {
                                Vec::new()
                            } else {
                                vec![f[2].to_string()]
                            },
                            weak: weak.then(|| f[2].to_string()),
                            reference: (!weak).then(|| f[2].to_string()),
                        })
                    }
                    ("ROOTS", 2) => model.roots = parse_list(f[1]),
                    ("ACT", 3) => {
                        let mut a = NamedActivation::new();
                        for p in parse_points(f[2])? {
                            a.insert(p.axis, p.value);
                        }
                        pending.push((cur, f[1].to_string(), a));
                    }
                    // answers of the upstream verifier are not conformance targets
                    ("VERIFY", 3) => {}
                    ("END", 1) => current = None,
                    _ => return fail(format!("unexpected input line {line:?}")),
                }
                if let Some(b) = bind {
                    for t in &b.tags {
                        add_choice(&mut model.axes, &t.axis, &t.value);
                    }
                    model.binds.push(b);
                }
            }
            "OUTPUT" => match f[0] {
                "PLAN" => {
                    let parts: Vec<&str> = line.splitn(4, ' ').collect();
                    if parts.len() != 4 {
                        return fail(format!("unexpected answer {line:?}"));
                    }
                    let answer = if parts[3].starts_with("ERR") {
                        "ERR".to_string()
                    } else if parts[3].starts_with("OK ") {
                        parts[3].to_string()
                    } else {
                        return fail(format!("the oracle neither planned nor refused: {line:?}"));
                    };
                    answers.insert(format!("{} {}", parts[1], parts[2]), answer);
                }
                "VER" => {}
                _ => return fail(format!("unexpected answer {line:?}")),
            },
            _ => return fail(format!("line outside a section: {line:?}")),
        }
    }
    let mut cases = Vec::new();
    for (model, act_id, activation) in pending {
        let id = format!("{} {act_id}", models[model].id);
        let upstream = answers
            .get(&id)
            .ok_or_else(|| format!("no answer for model and activation {id}"))?
            .clone();
        cases.push(Case {
            model,
            act_id,
            activation,
            upstream,
        });
    }
    Ok(Corpus {
        header,
        models,
        cases,
    })
}

/// Shapes random models.
pub struct GenOptions {
    pub sets: bool,
    pub mutators: bool,
    pub max_keys: usize,
    pub max_axes: usize,
}

/// A random acyclic model, without elements that share an implementation and with an untagged
/// definition for every mutated key.
///
/// The bound of every loop is drawn anew before each iteration, as in the generator this one
/// copies, so that the sizes have the same distribution.
pub fn generate(r: &mut Rng, id: &str, o: &GenOptions) -> Model {
    let n_axes = 1 + r.intn(o.max_axes);
    let mut pool: Vec<(String, Vec<String>)> = Vec::new();
    for i in 0..n_axes {
        let mut values = Vec::new();
        while values.len() < 2 + r.intn(2) {
            values.push(format!("v{}", values.len()));
        }
        pool.push((format!("x{i}"), values));
    }
    let rand_tags = |r: &mut Rng, p: f64| -> Vec<NamedPoint> {
        let mut ts = Vec::new();
        for (axis, values) in &pool {
            if r.chance(p) {
                ts.push(NamedPoint {
                    axis: axis.clone(),
                    value: values[r.intn(values.len())].clone(),
                });
            }
        }
        ts
    };
    let n_keys = 2 + r.intn(o.max_keys - 1);
    let is_set: Vec<bool> = (0..n_keys).map(|_| o.sets && r.chance(0.25)).collect();
    let name = |i: usize| {
        if is_set[i] {
            format!("s{i}")
        } else {
            format!("k{i}")
        }
    };
    let rand_deps = |r: &mut Rng, i: usize| -> Vec<String> {
        ((i + 1)..n_keys)
            .filter(|_| r.chance(0.35))
            .map(name)
            .collect()
    };
    let mut seq = 0;
    let mut next_id = |prefix: &str| {
        seq += 1;
        format!("{prefix}{seq}")
    };
    let mut sets = Vec::new();
    let mut binds = Vec::new();
    let bind = |id: String, kind: BindKind, key: String, tags, deps| Bind {
        id,
        kind,
        key,
        tags,
        deps,
        weak: None,
        reference: None,
    };
    for (i, &set) in is_set.iter().enumerate() {
        if set {
            sets.push(name(i));
            let mut e = 0;
            while e < r.intn(4) {
                e += 1;
                let tags = rand_tags(r, 0.35);
                let deps = rand_deps(r, i);
                binds.push(bind(
                    next_id("e"),
                    BindKind::SetElement,
                    name(i),
                    tags,
                    deps,
                ));
            }
        } else if o.mutators && r.chance(0.25) {
            let deps = rand_deps(r, i);
            binds.push(bind(
                next_id("b"),
                BindKind::Plain,
                name(i),
                Vec::new(),
                deps,
            ));
            // tagged alternatives beside the default
            let mut q = 0;
            while q < r.intn(3) {
                q += 1;
                let tags = rand_tags(r, 0.45);
                let deps = rand_deps(r, i);
                binds.push(bind(next_id("b"), BindKind::Plain, name(i), tags, deps));
            }
            let mut q = 0;
            while q < 1 + r.intn(2) {
                q += 1;
                let tags = rand_tags(r, 0.3);
                let deps = rand_deps(r, i);
                binds.push(bind(next_id("m"), BindKind::Mutator, name(i), tags, deps));
            }
        } else {
            let mut q = 0;
            while q < r.intn(5) {
                q += 1;
                let tags = rand_tags(r, 0.45);
                let deps = rand_deps(r, i);
                binds.push(bind(next_id("b"), BindKind::Plain, name(i), tags, deps));
            }
        }
    }
    let mut roots = vec![name(0)];
    if n_keys > 2 && r.chance(0.3) {
        roots.push(name(1));
    }
    Model::new(id, roots, sets, binds)
}
