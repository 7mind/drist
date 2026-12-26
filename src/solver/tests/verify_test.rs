use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::super::{
    Activation, Binding, Compiled, Defect, Finding, Issue, IssueKind, Kind, Point, Problem,
    Solution, State, Status, Verdict, VerifyOptions, complete, eval,
};
use super::conformance::{Model, Translation};
use super::notation::{def, model, pts};
use super::support::Rng;

// ---- the oracle: plan under every complete permitted activation ----

struct Oracle {
    /// complete permitted activations under which planning fails
    failing: HashSet<Activation>,
    /// the issues that are not cycles
    issues: HashSet<IssueKey>,
    cycles: bool,
    used: Vec<bool>,
    reached: Vec<bool>,
    unused: Vec<usize>,
    /// the number of complete permitted activations
    space: usize,
}

type IssueKey = (IssueKind, usize, Vec<usize>);

fn issue_key(is: &Issue) -> IssueKey {
    (is.kind, is.key, is.bindings.clone())
}

fn excluded(ex: &[Vec<Point>], a: &[Option<usize>]) -> bool {
    ex.iter().any(|conj| eval(conj, a).0 == State::Satisfied)
}

/// The complete activations of a problem.
fn complete_activations(p: &Problem) -> Vec<Activation> {
    let mut acts: Vec<Activation> = vec![vec![None; p.axes.len()]];
    for (axis, &n) in p.axes.iter().enumerate() {
        let mut next = Vec::new();
        for a in &acts {
            for ch in 0..n {
                let mut b = a.clone();
                b[axis] = Some(ch);
                next.push(b);
            }
        }
        acts = next;
    }
    acts
}

fn selected(sol: &Solution, k: usize) -> impl Iterator<Item = &usize> {
    sol.def[k]
        .iter()
        .chain(&sol.mutators[k])
        .chain(&sol.members[k])
}

fn exhaustive(c: &Compiled, ex: &[Vec<Point>]) -> Oracle {
    let p = c.problem();
    let mut o = Oracle {
        failing: HashSet::new(),
        issues: HashSet::new(),
        cycles: false,
        used: vec![false; p.bindings.len()],
        reached: vec![false; p.keys],
        unused: Vec::new(),
        space: 0,
    };
    let all = complete_activations(p);
    for a in &all {
        if excluded(ex, a) {
            continue;
        }
        o.space += 1;
        let sol = c.solve(a).expect("a complete activation is valid");
        if !sol.ok() {
            o.failing.insert(a.clone());
        }
        for is in &sol.issues {
            if is.kind == IssueKind::Cycle {
                o.cycles = true;
            } else {
                o.issues.insert(issue_key(is));
            }
        }
        for k in 0..p.keys {
            if sol.status[k] != Status::Unreached {
                o.reached[k] = true;
            }
            if sol.status[k] != Status::Bound {
                continue;
            }
            for &b in selected(&sol, k) {
                o.used[b] = true;
            }
        }
    }
    // never selected, although the key is reached and the tags hold somewhere that is permitted
    for (i, b) in p.bindings.iter().enumerate() {
        if b.kind == Kind::WeakElement || !o.reached[b.key] || o.used[i] {
            continue;
        }
        if all
            .iter()
            .any(|a| eval(&b.tags, a).0 == State::Satisfied && !excluded(ex, a))
        {
            o.unused.push(i);
        }
    }
    o
}

fn covers(general: &[Option<usize>], specific: &[Option<usize>]) -> bool {
    general
        .iter()
        .zip(specific)
        .all(|(g, s)| g.is_none() || g == s)
}

/// Checks that the keys depend on each other in a circle under a solution.
fn real_cycle(c: &Compiled, sol: &Solution, keys: &[usize]) -> bool {
    let p = c.problem();
    keys.iter().enumerate().all(|(i, &k)| {
        let next = keys[(i + 1) % keys.len()];
        if sol.status[k] != Status::Bound && sol.status[k] != Status::Delegated {
            return false;
        }
        (sol.status[k] == Status::Delegated && p.fallback[k] == Some(next))
            || selected(sol, k).any(|&b| p.bindings[b].deps.contains(&next))
    })
}

/// Verifies a problem and checks the verdict against the oracle.
fn compare(what: &str, c: &Compiled, ex: &[Vec<Point>]) -> Verdict {
    let p = c.problem();
    let v = c
        .verify(&VerifyOptions {
            excluded: ex.to_vec(),
            budget: 0,
            keep_all_findings: true,
        })
        .unwrap_or_else(|e| panic!("{what}: {e}"));
    let all = &v.all_findings;
    let o = exhaustive(c, ex);
    let fail = |msg: String| -> ! { panic!("{what}: {msg}\nproblem: {p:?}\nexcluded: {ex:?}") };
    if v.incomplete {
        fail(format!("incomplete after {} pairs", v.examined));
    }
    if v.ok() != o.failing.is_empty() {
        fail(format!(
            "verdict ok={}, but {} of {} permitted activations fail",
            v.ok(),
            o.failing.len(),
            o.space
        ));
    }

    // every finding is true: wherever its cube is permitted, planning fails with that issue
    let mut solutions: HashMap<Activation, Solution> = HashMap::new();
    let mut covered: HashSet<Activation> = HashSet::new();
    let space = complete_activations(p);
    for f in all {
        if !complete(&f.example) || excluded(ex, &f.example) || !covers(&f.cube, &f.example) {
            fail(format!(
                "finding {f:?}: the example is not a complete permitted activation inside the cube"
            ));
        }
        for a in &space {
            if excluded(ex, a) || !covers(&f.cube, a) {
                continue;
            }
            covered.insert(a.clone());
            let sol = solutions
                .entry(a.clone())
                .or_insert_with(|| c.solve(a).expect("a complete activation is valid"));
            let found = sol.issues.iter().any(|is| {
                if f.issue.kind == IssueKind::Cycle {
                    is.kind == IssueKind::Cycle && real_cycle(c, sol, &f.issue.cycle)
                } else {
                    issue_key(is) == issue_key(&f.issue)
                }
            });
            if !found {
                fail(format!(
                    "finding {f:?} does not hold under {a:?}: planning reports {:?}",
                    sol.issues
                ));
            }
        }
    }
    // and nothing is missed: every failing activation is inside the cube of a finding
    for a in &o.failing {
        if !covered.contains(a) {
            fail(format!(
                "planning fails under {a:?}, no finding covers it (findings: {all:?})"
            ));
        }
    }
    // the reported findings are the distinct issues
    let mut reported = HashSet::new();
    let mut cycles = false;
    for f in &v.findings {
        if f.issue.kind == IssueKind::Cycle {
            cycles = true;
            continue;
        }
        if !reported.insert(issue_key(&f.issue)) {
            fail(format!(
                "the issue {:?} is reported twice",
                issue_key(&f.issue)
            ));
        }
    }
    if reported != o.issues || cycles != o.cycles {
        fail(format!(
            "reported issues {reported:?} (cycles: {cycles}), planning shows {:?} (cycles: {})",
            o.issues, o.cycles
        ));
    }
    // which bindings are ever selected, which keys are ever reached
    if v.used != o.used {
        fail(format!("used {:?}, planning says {:?}", v.used, o.used));
    }
    if v.reached != o.reached {
        fail(format!(
            "reached {:?}, planning says {:?}",
            v.reached, o.reached
        ));
    }
    if v.unused != o.unused {
        fail(format!(
            "unused bindings {:?}, planning says {:?}",
            v.unused, o.unused
        ));
    }
    // a finding counts the partial activations under which it was made
    let regions: usize = v.findings.iter().map(|f| f.regions).sum();
    if regions != all.len() {
        fail(format!(
            "{} findings were made, the reported ones count {regions}",
            all.len()
        ));
    }
    v
}

// ---- random problems ----

#[derive(Clone, Copy, Debug)]
pub(super) struct Shape {
    /// dependencies in any direction, also on the key itself
    pub cycles: bool,
    pub sets: bool,
    pub mutators: bool,
    /// provided keys and fallbacks
    pub outside: bool,
    pub max_keys: usize,
    pub max_axes: usize,
    /// 0 none, 1 independent conjunctions, 2 conjunctions that forbid a region only together
    pub exclusion: usize,
}

pub(super) fn random_problem(r: &mut Rng, s: &Shape) -> Problem {
    let n_axes = 1 + r.intn(s.max_axes);
    let axes: Vec<usize> = (0..n_axes).map(|_| 2 + r.intn(2)).collect();
    let keys = 2 + r.intn(s.max_keys - 1);
    let mut p = Problem {
        axes,
        keys,
        bindings: Vec::new(),
        is_set: vec![false; keys],
        provided: vec![false; keys],
        fallback: vec![None; keys],
        roots: Vec::new(),
    };
    let tags = |r: &mut Rng, axes: &[usize], prob: f64| -> Vec<Point> {
        let mut ts = Vec::new();
        for (axis, &n) in axes.iter().enumerate() {
            if r.chance(prob) {
                ts.push(Point {
                    axis,
                    choice: r.intn(n),
                });
            }
        }
        ts
    };
    let deps = |r: &mut Rng, k: usize| -> Vec<usize> {
        let mut ds = Vec::new();
        for d in 0..keys {
            if d > k && r.chance(0.35)
                || s.cycles && d < k && r.chance(0.12)
                || s.cycles && d == k && r.chance(0.03)
            {
                ds.push(d);
            }
        }
        ds
    };
    for k in 0..keys {
        if s.sets && r.chance(0.25) {
            p.is_set[k] = true;
            for _ in 0..r.intn(4) {
                let t = tags(r, &p.axes, 0.35);
                let d = deps(r, k);
                let mut kind = Kind::Element;
                if d.len() == 1 && r.intn(2) == 0 {
                    kind = Kind::WeakElement;
                }
                p.bindings.push(Binding {
                    key: k,
                    kind,
                    tags: t,
                    deps: d,
                });
            }
            continue;
        }
        for _ in 0..r.intn(4) {
            let t = tags(r, &p.axes, 0.45);
            let d = deps(r, k);
            p.bindings.push(Binding {
                key: k,
                kind: Kind::Define,
                tags: t,
                deps: d,
            });
        }
        if s.mutators && r.chance(0.3) {
            for _ in 0..1 + r.intn(2) {
                let t = tags(r, &p.axes, 0.3);
                // a mutator does not list the key it mutates
                let d: Vec<usize> = deps(r, k).into_iter().filter(|&d| d != k).collect();
                p.bindings.push(Binding {
                    key: k,
                    kind: Kind::Mutate,
                    tags: t,
                    deps: d,
                });
            }
        }
        if s.outside {
            let x = r.float();
            if x < 0.15 {
                p.provided[k] = true;
            } else if x < 0.3 && keys > 1 {
                let mut f = r.intn(keys - 1);
                if f >= k {
                    f += 1;
                }
                if s.cycles || f > k {
                    p.fallback[k] = Some(f);
                }
            }
        }
    }
    p.roots = vec![0];
    if r.chance(0.3) {
        p.roots.push(1);
    }
    p
}

pub(super) fn random_exclusions(r: &mut Rng, p: &Problem, mode: usize) -> Vec<Vec<Point>> {
    let point = |r: &mut Rng, axis: usize| Point {
        axis,
        choice: r.intn(p.axes[axis]),
    };
    let mut ex = Vec::new();
    let independent = |r: &mut Rng, ex: &mut Vec<Vec<Point>>| {
        for _ in 0..r.intn(3) {
            let mut conj = Vec::new();
            for axis in 0..p.axes.len() {
                if r.chance(0.5) {
                    conj.push(point(r, axis));
                }
            }
            if !conj.is_empty() {
                ex.push(conj);
            }
        }
    };
    match mode {
        1 => independent(r, &mut ex),
        2 => {
            // one conjunction per choice of a pivot axis, all with the same other points: together
            // they forbid a region that none of them forbids alone
            if p.axes.len() < 2 {
                independent(r, &mut ex);
            } else {
                let pivot = r.intn(p.axes.len());
                let mut shared = Vec::new();
                for axis in 0..p.axes.len() {
                    if axis != pivot && r.chance(0.5) {
                        shared.push(point(r, axis));
                    }
                }
                for ch in 0..p.axes[pivot] {
                    if r.chance(0.15) {
                        continue; // a hole now and then
                    }
                    let mut conj = vec![Point {
                        axis: pivot,
                        choice: ch,
                    }];
                    conj.extend_from_slice(&shared);
                    ex.push(conj);
                }
                independent(r, &mut ex);
            }
        }
        _ => {}
    }
    ex
}

pub(super) const SHAPES: [Shape; 8] = {
    const BASE: Shape = Shape {
        cycles: false,
        sets: false,
        mutators: false,
        outside: false,
        max_keys: 6,
        max_axes: 3,
        exclusion: 0,
    };
    [
        BASE,
        Shape {
            sets: true,
            mutators: true,
            ..BASE
        },
        Shape {
            sets: true,
            mutators: true,
            exclusion: 1,
            ..BASE
        },
        Shape {
            sets: true,
            mutators: true,
            exclusion: 2,
            ..BASE
        },
        Shape {
            cycles: true,
            max_keys: 5,
            ..BASE
        },
        Shape {
            cycles: true,
            sets: true,
            mutators: true,
            exclusion: 1,
            ..BASE
        },
        Shape {
            cycles: true,
            sets: true,
            mutators: true,
            outside: true,
            max_keys: 7,
            max_axes: 4,
            exclusion: 2,
        },
        Shape {
            cycles: false,
            sets: true,
            mutators: true,
            outside: true,
            max_keys: 8,
            max_axes: 4,
            exclusion: 1,
        },
    ]
};

const AGREEMENT_SEED: u64 = 20261206;
const AGREEMENT_PROBLEMS: usize = 40_000;

/// The gate of the verifier: on random problems its verdict is compared with planning under every
/// complete permitted activation. Every finding must hold wherever its cube is permitted, every
/// failing activation must be inside the cube of a finding, and the bindings ever selected and the
/// keys ever reached must be the same.
#[test]
fn verify_agrees_with_exhaustive_planning() {
    let n = AGREEMENT_PROBLEMS;
    let mut r = Rng::new(AGREEMENT_SEED);
    let (mut failing, mut with_cycles, mut with_exclusions, mut unused) = (0, 0, 0, 0);
    for i in 0..n {
        let s = &SHAPES[i % SHAPES.len()];
        let p = random_problem(&mut r, s);
        let c = Compiled::new(p).unwrap_or_else(|e| panic!("problem {i}: {e}"));
        let ex = random_exclusions(&mut r, c.problem(), s.exclusion);
        let v = compare(&format!("problem {i}"), &c, &ex);
        if !v.ok() {
            failing += 1;
        }
        if v.findings.iter().any(|f| f.issue.kind == IssueKind::Cycle) {
            with_cycles += 1;
        }
        if !ex.is_empty() {
            with_exclusions += 1;
        }
        if !v.unused.is_empty() {
            unused += 1;
        }
    }
    eprintln!(
        "{n} problems: {failing} fail verification, {with_cycles} with a realisable cycle, {with_exclusions} with exclusions, {unused} with a binding that is never selected"
    );
    assert!(
        failing >= n / 4 && failing <= n * 9 / 10 && with_cycles >= n / 100 && unused >= n / 20,
        "the test lost its subject"
    );
}

// ---- hand-written cases ----

fn verify_model(m: &Model, exclusions: &[&str]) -> (Translation, Verdict) {
    let tr = m.translate().expect("the model translates");
    let ex: Vec<Vec<Point>> = exclusions
        .iter()
        .map(|e| {
            pts(e)
                .iter()
                .map(|p| Point {
                    axis: tr
                        .axes
                        .iter()
                        .position(|a| *a == p.axis)
                        .expect("a known axis"),
                    choice: m.axes[&p.axis]
                        .iter()
                        .position(|v| *v == p.value)
                        .expect("a known choice"),
                })
                .collect()
        })
        .collect();
    let v = compare(&m.id, &tr.compiled, &ex);
    (tr, v)
}

fn unused_ids(m: &Model, v: &Verdict) -> String {
    let mut ids: Vec<&str> = v.unused.iter().map(|&b| m.binds[b].id.as_str()).collect();
    ids.sort();
    ids.join(" ")
}

// Transcribed from upstream PlanVerifierTest at izumi 27fc6cf7. The last column is what the
// upstream verifier answers. Where it fails a module because a binding can never be selected
// (ShadowedActivation), every complete activation still plans: here that is the list of unused
// bindings, not a failure. Where it fails with UnsaturatedAxis, the bindings in question are
// unreachable under every activation, and are unused here. A binding that is only ever part of a
// conflict is never selected either, so it is unused as well.
#[test]
fn upstream_verifier_expectations() {
    let f1 = |more: Vec<super::conformance::Bind>| {
        let mut binds = vec![def("A", "F1", "a1:a", &[]), def("B", "F1", "a1:b", &["F2"])];
        binds.extend(more);
        binds
    };
    let cases: Vec<(&str, Model, bool, &str, &str)> = vec![
        (
            "simple axis",
            model(
                "F1",
                "",
                f1(vec![
                    def("C", "F2", "a2:c", &[]),
                    def("D", "F2", "a2:d", &[]),
                ]),
            ),
            true,
            "",
            "passes",
        ),
        (
            "axis fork that mentions the only applicable axis",
            model(
                "F1",
                "",
                f1(vec![
                    def("C", "F2", "a1:b a2:c", &[]),
                    def("D", "F2", "a1:b a2:d", &[]),
                ]),
            ),
            true,
            "",
            "passes",
        ),
        (
            "only choice along the only applicable axis",
            model("F1", "", f1(vec![def("C", "F2", "a1:b", &[])])),
            true,
            "",
            "passes",
        ),
        (
            "axis fork with inapplicable axes",
            model(
                "F1",
                "",
                f1(vec![
                    def("C", "F2", "a1:a a2:c", &[]),
                    def("D", "F2", "a1:a a2:d", &[]),
                ]),
            ),
            false,
            "C D",
            "UnsaturatedAxis",
        ),
        (
            "only choice along inapplicable axis",
            model("F1", "", f1(vec![def("C", "F2", "a1:a", &[])])),
            false,
            "C",
            "UnsaturatedAxis",
        ),
        (
            "missing import only for ImplB",
            model("F1", "", f1(vec![])),
            false,
            "",
            "MissingImport",
        ),
        (
            "conflicting activations",
            model(
                "F1",
                "",
                vec![
                    def("1", "F1", "a1:a", &[]),
                    def("2", "F1", "a1:b", &[]),
                    def("3", "F1", "a2:c", &[]),
                    def("4", "F1", "a2:d", &[]),
                ],
            ),
            false,
            "1 2 3 4",
            "UnsolvableConflict",
        ),
        (
            "axis-less unsolvable conflicts",
            model(
                "F1",
                "",
                vec![def("1", "F1", "", &[]), def("2", "F1", "", &[])],
            ),
            false,
            "1 2",
            "DuplicateActivations",
        ),
        (
            "less-specific activations",
            model(
                "F1",
                "",
                vec![
                    def("A", "F1", "a1:a", &[]),
                    def("A2", "F1", "a1:a a2:c", &[]),
                    def("B", "F1", "a1:b", &["F2"]),
                    def("C", "F2", "a2:c", &[]),
                    def("D", "F2", "a2:d", &[]),
                ],
            ),
            true,
            "",
            "passes",
        ),
        (
            "specificity activation chains",
            model(
                "F1",
                "",
                vec![
                    def("A2", "F1", "a1:a", &[]),
                    def("A5", "F1", "a1:a a2:d", &[]),
                    def("A4", "F1", "a1:a a2:c a3:f", &[]),
                    def("B", "F1", "a1:b a2:c", &["F2"]),
                    def("A6", "F1", "a1:b a2:d", &[]),
                    def("CE", "F2", "a2:c a3:e", &[]),
                    def("C", "F2", "a2:c", &[]),
                ],
            ),
            true,
            "",
            "passes",
        ),
        (
            "shadowed activations",
            model(
                "F1",
                "",
                vec![
                    def("A", "F1", "a1:a", &[]),
                    def("A2", "F1", "a1:a a2:c", &[]),
                    def("A3", "F1", "a1:a a2:d", &[]),
                    def("A4", "F1", "a1:b", &[]),
                ],
            ),
            true,
            "A",
            "ShadowedActivation",
        ),
        (
            "shadowed defaults",
            model(
                "F1",
                "",
                vec![
                    def("A", "F1", "", &[]),
                    def("A2", "F1", "a1:a", &[]),
                    def("A3", "F1", "a1:b", &[]),
                ],
            ),
            true,
            "A",
            "ShadowedActivation",
        ),
        (
            "shadowed activations in specificity chains",
            model(
                "F1",
                "",
                vec![
                    def("A", "F1", "a1:a", &[]),
                    def("A5", "F1", "a1:a a2:d", &[]),
                    def("A2", "F1", "a1:a a2:c", &[]),
                    def("A3", "F1", "a1:a a2:c a3:e", &[]),
                    def("A4", "F1", "a1:a a2:c a3:f", &[]),
                    def("A6", "F1", "a1:b", &[]),
                ],
            ),
            true,
            "A A2",
            "ShadowedActivation, twice",
        ),
    ];
    let mut failures = Vec::new();
    for (name, m, ok, unused, upstream) in cases {
        let (_, v) = verify_model(&m, &[]);
        if v.ok() != ok {
            failures.push(format!(
                "{name}: ok={}, want {ok} (upstream: {upstream}); findings {:?}",
                v.ok(),
                v.findings
            ));
        }
        let got = unused_ids(&m, &v);
        if got != unused {
            failures.push(format!(
                "{name}: unused {got:?}, want {unused:?} (upstream: {upstream})"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// The choices of an axis are declared, not inferred from the tags. An untagged default beside a
// binding for repo:prod is selected under every other choice of repo, if there is one.
#[test]
fn declared_choices_keep_a_default_alive() {
    let mut m = model(
        "T",
        "",
        vec![def("I0", "T", "", &[]), def("I1", "T", "repo:prod", &[])],
    );
    let (_, v) = verify_model(&m, &[]);
    assert!(
        v.ok() && unused_ids(&m, &v) == "I0",
        "with prod as the only choice the default is never selected: {v:?}"
    );
    m.declare("repo", &["dummy"]);
    let (_, v) = verify_model(&m, &[]);
    assert!(
        v.ok() && unused_ids(&m, &v).is_empty(),
        "with a second choice the default is selected: {v:?}"
    );
    // with dummy excluded the default is unused again; with prod excluded the binding for prod
    // could not apply anyway, which is not worth a report
    let (_, v) = verify_model(&m, &["repo:dummy"]);
    assert_eq!(unused_ids(&m, &v), "I0", "dummy excluded");
    let (_, v) = verify_model(&m, &["repo:prod"]);
    assert!(
        v.ok() && unused_ids(&m, &v).is_empty(),
        "prod excluded: unused {:?}",
        unused_ids(&m, &v)
    );
    // a binding of a key that the roots never reach is not unused: it is not looked at
    let far = model(
        "T",
        "",
        vec![
            def("t", "T", "", &[]),
            def("u", "U", "", &[]),
            def("w", "W", "repo:prod", &["U"]),
        ],
    );
    let (_, v) = verify_model(&far, &[]);
    assert!(
        v.ok() && unused_ids(&far, &v).is_empty(),
        "bindings out of reach were reported: {}",
        unused_ids(&far, &v)
    );
}

// The two holes of the upstream verifier that the specification describes: a product of two axes
// that is not covered, although each axis taken alone is.
#[test]
fn holes_across_two_axes_are_found() {
    let m = model(
        "K",
        "",
        vec![
            def("b10", "K", "x0:v1 x1:v0", &[]),
            def("b11", "K", "x0:v0 x1:v1", &[]),
        ],
    );
    let (tr, v) = verify_model(&m, &[]);
    // one issue, found in both uncovered corners
    assert!(
        !v.ok()
            && v.findings.len() == 1
            && v.findings[0].issue.kind == IssueKind::Missing
            && v.findings[0].regions == 2,
        "findings = {:?}",
        v.findings
    );
    // the counterexample is one of the two uncovered corners
    let ex = &v.findings[0].example;
    assert_eq!(ex[0], ex[1], "counterexample {ex:?} on axes {:?}", tr.axes);
}

// A region that only several exclusions forbid together must not count as examined: the same part
// of the graph is reached again where it is permitted, and fails there. Random problems rarely
// have this shape.
#[test]
fn jointly_excluded_region() {
    let m = model(
        "R",
        "",
        vec![
            def("r0", "R", "s:v0", &["K"]),
            def("r1", "R", "s:v1", &["K"]),
            def("k1", "K", "q:v1", &[]), // nothing for q:v0
            def("y", "Y", "q:v0", &[]),
            def("z0", "Z", "p:v0", &[]),
            def("z1", "Z", "p:v1", &[]),
        ],
    );
    let (_, v) = verify_model(&m, &["p:v0 s:v0 q:v0", "p:v1 s:v0 q:v0"]);
    assert!(
        !v.ok() && v.findings.len() == 1 && v.findings[0].issue.kind == IssueKind::Missing,
        "the failure under s:v1 q:v0 was missed: {v:?}"
    );
    // with the other half forbidden as well, nothing fails
    let (_, v) = verify_model(&m, &["p:v0 s:v0 q:v0", "p:v1 s:v0 q:v0", "s:v1 q:v0"]);
    assert!(v.ok(), "findings = {:?}", v.findings);
}

fn cycle_text(f: &Finding) -> String {
    let keys: Vec<String> = f.issue.cycle.iter().map(usize::to_string).collect();
    format!("[{}]", keys.join(" "))
}

// A cycle among the possible dependencies is a failure only if some activation selects all its
// edges at once.
#[test]
fn cycles_must_be_realisable() {
    // x depends on y under prod only, y depends on x always: a cycle under prod
    let real = model(
        "Y",
        "",
        vec![
            def("xp", "X", "repo:prod", &["Y"]),
            def("xd", "X", "repo:dummy", &[]),
            def("y", "Y", "", &["X"]),
        ],
    );
    let (tr, v) = verify_model(&real, &[]);
    assert!(
        v.findings.len() == 1
            && v.findings[0].issue.kind == IssueKind::Cycle
            && v.findings[0].issue.cycle.len() == 2,
        "findings = {:?}",
        v.findings
    );
    let prod = real.axes["repo"].iter().position(|c| c == "prod");
    let f = &v.findings[0];
    assert!(
        f.cube[0] == prod && f.example[0] == prod,
        "the cycle is under repo:prod, found under {:?} (axes {:?})",
        f.cube,
        tr.axes
    );
    let (_, v) = verify_model(&real, &["repo:prod"]);
    assert!(v.ok(), "with prod excluded nothing fails: {:?}", v.findings);
    // x depends on y under prod, y on x under dummy: no activation has both edges
    let never = model(
        "X",
        "",
        vec![
            def("xp", "X", "repo:prod", &["Y"]),
            def("xd", "X", "repo:dummy", &[]),
            def("yd", "Y", "repo:dummy", &["X"]),
            def("yp", "Y", "repo:prod", &[]),
        ],
    );
    let (_, v) = verify_model(&never, &[]);
    assert!(
        v.ok(),
        "a cycle that no activation selects was reported: {:?}",
        v.findings
    );
    // a key that depends on itself
    let selfdep = model("S", "", vec![def("s", "S", "", &["S"])]);
    let (_, v) = verify_model(&selfdep, &[]);
    assert!(
        v.findings.len() == 1 && v.findings[0].issue.cycle.len() == 1,
        "findings = {:?}",
        v.findings
    );
    // One cycle met from different sides is one finding. Under r:a the walk goes K, Y, X and closes
    // the cycle of X and Y at Y; under r:b it goes K, X, Y and closes it at X.
    let sides = model(
        "K",
        "",
        vec![
            def("ka", "K", "r:a", &["Y"]),
            def("kb", "K", "r:b", &["X"]),
            def("x", "X", "", &["Y"]),
            def("y", "Y", "", &["X", "K"]),
        ],
    );
    let (_, v) = verify_model(&sides, &[]);
    let mut cycles: Vec<String> = v.findings.iter().map(cycle_text).collect();
    cycles.sort();
    // keys by first mention: K=0, Y=1, X=2; the cycles are {K,Y}, {K,X,Y} and {Y,X}
    assert_eq!(cycles.join(" "), "[0 1] [0 2 1] [1 2]");
}

// Go's version also refuses a negative budget, which these types cannot express.
#[test]
fn verify_options() {
    let m = model(
        "K",
        "",
        vec![def("a", "K", "x:v0", &[]), def("b", "K", "x:v1", &[])],
    );
    let tr = m.translate().expect("the model translates");
    let c = &tr.compiled;
    let options = |excluded: Vec<Vec<Point>>, budget: usize| VerifyOptions {
        excluded,
        budget,
        keep_all_findings: false,
    };
    let pt = |axis, choice| Point { axis, choice };
    type Matches = fn(&Defect) -> bool;
    let refused: Vec<(&str, VerifyOptions, Matches)> = vec![
        ("is empty", options(vec![vec![]], 0), |d| {
            matches!(d, Defect::EmptyExclusion { exclusion: 0 })
        }),
        ("invalid point", options(vec![vec![pt(0, 7)]], 0), |d| {
            matches!(d, Defect::InvalidExclusionPoint { exclusion: 0, .. })
        }),
        (
            "two points on axis",
            options(vec![vec![pt(0, 0), pt(0, 1)]], 0),
            |d| {
                matches!(
                    d,
                    Defect::TwoExclusionPointsOnAxis {
                        exclusion: 0,
                        axis: 0
                    }
                )
            },
        ),
    ];
    for (name, o, matches) in &refused {
        match c.verify(o) {
            Ok(v) => panic!("{name}: accepted with {v:?}"),
            Err(e) => assert!(
                e.defects().len() == 1 && matches(&e.defects()[0]),
                "{name}: {e}"
            ),
        }
    }
    // a budget that does not suffice: the verdict says so and is not a success
    let v = c.verify(&options(vec![], 1)).expect("valid options");
    assert!(
        v.incomplete && !v.ok() && v.examined == 1,
        "verdict = {v:?}"
    );
    let v = c.verify(&options(vec![], 3)).expect("valid options");
    assert!(
        !v.incomplete && v.ok() && v.examined == 3,
        "three pairs suffice: {v:?}"
    );
    // the same problem gives the same verdict
    let a = c.verify(&options(vec![], 0)).expect("valid options");
    let b = c.verify(&options(vec![], 0)).expect("valid options");
    assert_eq!(a, b, "two runs differ");
}

// ---- size ----

/// A problem in which every key has a binding under every activation, so that nothing lets
/// verification stop early. A third of the keys fork on one axis.
pub(super) fn layered(r: &mut Rng, keys: usize, axes: usize, choices: usize) -> Problem {
    /// how far ahead a dependency may be
    const REACH: usize = 40;
    let mut p = Problem {
        axes: vec![choices; axes],
        keys,
        bindings: Vec::new(),
        is_set: vec![false; keys],
        provided: vec![false; keys],
        fallback: vec![None; keys],
        roots: vec![0],
    };
    let deps = |r: &mut Rng, k: usize| -> Vec<usize> {
        let mut ds = Vec::new();
        for _ in 0..2 {
            if k + 1 >= keys {
                break;
            }
            ds.push(k + 1 + r.intn((keys - k - 1).min(REACH)));
        }
        ds
    };
    for k in 0..keys {
        if r.chance(0.3) {
            let axis = r.intn(axes);
            for ch in 0..choices {
                let d = deps(r, k);
                p.bindings.push(Binding {
                    key: k,
                    kind: Kind::Define,
                    tags: vec![Point { axis, choice: ch }],
                    deps: d,
                });
            }
        } else {
            let d = deps(r, k);
            p.bindings.push(Binding {
                key: k,
                kind: Kind::Define,
                tags: Vec::new(),
                deps: d,
            });
        }
    }
    p
}

struct Scale {
    keys: usize,
    axes: usize,
    choices: usize,
    /// The pairs examined for the problem that the seed gives; this generator is not Go's, so the
    /// numbers are not those of the original test.
    pairs: usize,
    /// A bound on the time in an optimised build.
    limit: Duration,
}

const SCALE_SEED: u64 = 1;

/// Verifies problems whose activation spaces are far too large to enumerate. The number of pairs
/// examined is fixed by the seed; it grows if partial activations that a more general one covers
/// are no longer dropped.
fn verify_layered(s: &Scale) {
    let c = Compiled::new(layered(
        &mut Rng::new(SCALE_SEED),
        s.keys,
        s.axes,
        s.choices,
    ))
    .expect("a layered problem is valid");
    let start = Instant::now();
    let v = c
        .verify(&VerifyOptions {
            excluded: Vec::new(),
            budget: 0,
            keep_all_findings: false,
        })
        .expect("valid options");
    let took = start.elapsed();
    assert!(v.ok(), "keys={}: verdict {:?}", s.keys, v.findings);
    eprintln!(
        "keys={} bindings={} axes={} x {}: {} pairs examined in {took:?}",
        s.keys,
        c.problem().bindings.len(),
        s.axes,
        s.choices,
        v.examined
    );
    assert_eq!(v.examined, s.pairs, "keys={}: pairs examined", s.keys);
    if !cfg!(debug_assertions) {
        assert!(
            took <= s.limit,
            "keys={} took {took:?}, more than {:?}",
            s.keys,
            s.limit
        );
    }
}

#[test]
fn verify_scale() {
    // 6,561 activations
    verify_layered(&Scale {
        keys: 2000,
        axes: 8,
        choices: 3,
        pairs: 23429,
        limit: Duration::from_secs(5),
    });
    // 65,536
    verify_layered(&Scale {
        keys: 5000,
        axes: 16,
        choices: 2,
        pairs: 37309,
        limit: Duration::from_secs(10),
    });
}

#[test]
#[ignore = "about 200 seconds in debug; run with --release -- --ignored"]
fn verify_scale_large() {
    // 3.5e9 activations
    verify_layered(&Scale {
        keys: 20000,
        axes: 20,
        choices: 3,
        pairs: 3249397,
        limit: Duration::from_secs(300),
    });
}

/// The seed inputs of the fuzz target of the original: the seed of the generator and which
/// features the problem has.
#[test]
fn fuzz_verify_seeds() {
    for seed in 0u64..16 {
        let bits = (seed * 37) as u16;
        let s = Shape {
            cycles: bits & 1 != 0,
            sets: bits & 2 != 0,
            mutators: bits & 4 != 0,
            outside: bits & 8 != 0,
            max_keys: 3 + usize::from(bits >> 4 & 7),
            max_axes: 1 + usize::from(bits >> 7 & 3),
            exclusion: usize::from(bits >> 9) % 3,
        };
        let mut r = Rng::new(seed);
        let p = random_problem(&mut r, &s);
        let c = Compiled::new(p).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        let ex = random_exclusions(&mut r, c.problem(), s.exclusion);
        compare(&format!("seed {seed}, shape {s:?}"), &c, &ex);
    }
}
