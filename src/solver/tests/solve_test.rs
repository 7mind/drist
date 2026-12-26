use std::collections::HashMap;

use super::super::{Binding, Compiled, Defect, IssueKind, Kind, Point, Problem, Solution, Status};
use super::conformance::{GenOptions, Model, generate, upstream_module_wide_failure};
use super::notation::{act, def, elem, model, mutator, render, solve};
use super::support::Rng;

struct Expect(&'static str, &'static str);

fn kinds(sol: &Solution) -> String {
    let ks: Vec<String> = sol.issues.iter().map(|i| i.kind.to_string()).collect();
    ks.join("; ")
}

// Expectations transcribed from upstream tests at izumi 27fc6cf7:
// distage-core/src/test/scala/izumi/distage/injector/AxisTest.scala and the injector assertions
// inside PlanVerifierTest.scala. A key that upstream leaves as an import shows as "import:key".
#[test]
fn upstream_injector_expectations() {
    let fork2 = || vec![def("C", "F2", "a2:c", &[]), def("D", "F2", "a2:d", &[])];
    let with = |mut binds: Vec<super::conformance::Bind>, more: Vec<super::conformance::Bind>| {
        binds.extend(more);
        binds
    };
    let tests: Vec<(&str, Model, Vec<Expect>)> = vec![
        (
            "AxisTest: choose between dependency implementations",
            model(
                "T",
                "",
                vec![
                    def("I0", "T", "repo:dummy", &[]),
                    def("I1", "T", "repo:prod", &[]),
                ],
            ),
            vec![Expect("repo:prod", "T=I1"), Expect("repo:dummy", "T=I0")],
        ),
        (
            "AxisTest: remove the sole existing implementation if the opposite axis is the current choice",
            model("T", "", vec![def("I0", "T", "repo:dummy", &[])]),
            vec![Expect("repo:prod", "import:T")],
        ),
        (
            "AxisTest: an implementation with no axis and one with the current/opposite/unset choice",
            model(
                "T",
                "",
                vec![def("I0", "T", "", &[]), def("I1", "T", "repo:prod", &[])],
            ),
            vec![
                Expect("repo:prod", "T=I1"),
                Expect("repo:dummy", "T=I0"),
                Expect("", "FAIL"),
                Expect("mode:prod", "FAIL"),
            ],
        ),
        (
            "AxisTest: an implementation with no axis and one with more choices than the current choice",
            model(
                "T",
                "",
                vec![
                    def("I0", "T", "", &[]),
                    def("I1", "T", "repo:prod mode:prod", &[]),
                ],
            ),
            vec![Expect("mode:prod", "FAIL")],
        ),
        (
            "AxisTest: a sole existing implementation with an axis is selected unless contradicted",
            model("T", "", vec![def("I1", "T", "repo:prod mode:prod", &[])]),
            vec![
                Expect("repo:prod", "T=I1"),
                Expect("mode:prod", "T=I1"),
                Expect("", "T=I1"),
            ],
        ),
        (
            "AxisTest #1221: choose set elements with expected axis tag",
            model(
                "S",
                "S",
                vec![
                    elem("e1", "S", "repo:prod", &[]),
                    elem("e2", "S", "repo:dummy", &[]),
                    elem("e5", "S", "", &[]),
                ],
            ),
            vec![Expect("repo:dummy", "S=[e2+e5]")],
        ),
        (
            "AxisTest #1221: throw on elements with at least one undefined axis",
            model(
                "S",
                "S",
                vec![elem("e1", "S", "repo:prod", &[]), elem("e5", "S", "", &[])],
            ),
            vec![Expect("", "FAIL")],
        ),
        (
            "AxisTest #1221: throw on elements with an undefined axis (several elements)",
            model(
                "S",
                "S",
                vec![
                    elem("e1", "S", "repo:prod", &[]),
                    elem("e2", "S", "repo:dummy", &[]),
                    elem("e3", "S", "repo:dummy mode:test", &[]),
                    elem("e5", "S", "", &[]),
                ],
            ),
            vec![Expect("", "FAIL")],
        ),
        (
            "AxisTest: exclude set elements with unselected unsaturated axis",
            model("S", "S", vec![elem("e1", "S", "repo:prod", &[])]),
            vec![Expect("repo:dummy", "S=[]"), Expect("repo:prod", "S=[e1]")],
        ),
        (
            "AxisTest: choose according to specificity rules, defaults module",
            model(
                "C",
                "",
                vec![
                    def("Green", "C", "", &[]),
                    def("RED", "C", "style:allcaps", &[]),
                ],
            ),
            vec![
                Expect("style:allcaps", "C=RED"),
                Expect("style:normal", "C=Green"),
                Expect("", "FAIL"),
            ],
        ),
        (
            "AxisTest: choose according to specificity rules, specificity module",
            model(
                "C",
                "",
                vec![
                    def("Blue", "C", "mode:test", &[]),
                    def("Green", "C", "mode:prod", &[]),
                    def("RED", "C", "mode:prod style:allcaps", &[]),
                ],
            ),
            vec![
                Expect("mode:prod style:allcaps", "C=RED"),
                Expect("mode:test style:allcaps", "C=Blue"),
                Expect("mode:prod style:normal", "C=Green"),
                Expect("mode:test", "C=Blue"),
                Expect("style:normal", "FAIL"),
            ],
        ),
        (
            "PlanVerifierTest: Verifier flags conflicting activations",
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
            vec![Expect("a1:b a2:d", "FAIL"), Expect("a1:b", "FAIL")],
        ),
        (
            "PlanVerifierTest: Verifier flags conflicting activations in dependency",
            model(
                "F1",
                "",
                vec![
                    def("B", "F1", "a1:a", &["F2"]),
                    def("B2", "F1", "a1:b", &["F2"]),
                    def("C", "F2", "a1:a", &[]),
                    def("D", "F2", "a1:b", &[]),
                    def("C2", "F2", "a2:c", &[]),
                    def("D2", "F2", "a2:d", &[]),
                ],
            ),
            vec![Expect("a1:b a2:d", "FAIL")],
        ),
        (
            "PlanVerifierTest: Verifier flags conflicting activations with partially shared axis",
            model(
                "F1",
                "",
                vec![
                    def("1", "F1", "a1:a a3:e", &[]),
                    def("2", "F1", "a1:b a3:f", &[]),
                    def("3", "F1", "a1:a a2:c", &[]),
                    def("4", "F1", "a1:b a2:d", &[]),
                ],
            ),
            vec![Expect("a1:b a2:d", "FAIL"), Expect("a1:b", "FAIL")],
        ),
        (
            "PlanVerifierTest: Verifier flags shadowed activations",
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
            vec![Expect("a1:a a2:c", "F1=A2"), Expect("a1:a", "FAIL")],
        ),
        (
            "PlanVerifierTest: Verifier flags shadowed defaults",
            model(
                "F1",
                "",
                vec![
                    def("A", "F1", "", &[]),
                    def("A2", "F1", "a1:a", &[]),
                    def("A3", "F1", "a1:b", &[]),
                ],
            ),
            vec![Expect("a1:b", "F1=A3"), Expect("", "FAIL")],
        ),
        (
            "PlanVerifierTest: Verifier handles less-specific activations",
            model(
                "F1",
                "",
                with(
                    vec![
                        def("A", "F1", "a1:a", &[]),
                        def("A2", "F1", "a1:a a2:c", &[]),
                        def("B", "F1", "a1:b", &["F2"]),
                    ],
                    fork2(),
                ),
            ),
            vec![
                Expect("a1:a", "FAIL"),
                Expect("a1:a a2:d", "F1=A"),
                Expect("a1:a a2:c", "F1=A2"),
                Expect("a1:b", "FAIL"),
                Expect("a1:b a2:c", "F1=B F2=C"),
                Expect("a1:b a2:d", "F1=B F2=D"),
            ],
        ),
        (
            "PlanVerifierTest: Verifier flags shadowed activations in specificity activation chains",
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
            vec![
                Expect("a1:a", "FAIL"),
                Expect("a1:a a2:d", "F1=A5"),
                Expect("a1:a a2:d a3:f", "F1=A5"),
                Expect("a1:a a2:c", "FAIL"),
                Expect("a1:a a2:c a3:e", "F1=A3"),
                Expect("a1:a a2:c a3:f", "F1=A4"),
                Expect("a1:b", "F1=A6"),
                Expect("a1:b a2:d", "F1=A6"),
                Expect("a1:b a2:c", "F1=A6"),
                Expect("a1:b a2:c a3:e", "F1=A6"),
            ],
        ),
        (
            "PlanVerifierTest: Verifier handles specificity activation chains",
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
            vec![
                Expect("a1:a", "FAIL"),
                Expect("a1:a a2:d", "F1=A5"),
                Expect("a1:a a2:d a3:f", "F1=A5"),
                Expect("a1:a a2:c", "FAIL"),
                Expect("a1:a a2:c a3:e", "F1=A2"),
                Expect("a1:a a2:c a3:f", "F1=A4"),
                Expect("a1:b", "FAIL"),
                Expect("a1:b a2:d", "F1=A6"),
                Expect("a1:b a2:c", "FAIL"),
                Expect("a1:b a2:c a3:e", "F1=B F2=CE"),
                Expect("a1:b a2:c a3:f", "F1=B F2=C"),
                Expect("a1:b a2:d a3:e", "F1=A6"),
                Expect("a1:b a2:d a3:f", "F1=A6"),
            ],
        ),
    ];
    let mut failures = Vec::new();
    for (name, mut m, cases) in tests {
        for Expect(a, want) in cases {
            let (tr, sol) = solve(&mut m, &act(a));
            let got = render(&m, &tr, &sol);
            if got != want {
                failures.push(format!(
                    "{name}\n  activation {{{a}}}: got {got:?}, want {want:?}; issues {:?}",
                    sol.issues
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Mutators: applied in declaration order when satisfied, dropped when contradicted, an error when
// their axis is unset, and their dependencies are reached.
#[test]
fn mutators() {
    let mut m = model(
        "X",
        "",
        vec![
            def("x", "X", "", &[]),
            mutator("m1", "X", "", &[]),
            mutator("m2", "X", "repo:prod", &["Y"]),
            mutator("m3", "X", "", &[]),
            def("y", "Y", "", &[]),
        ],
    );
    m.declare("repo", &["dummy"]);
    let (tr, sol) = solve(&mut m, &act("repo:prod"));
    let x = tr.key("X");
    assert!(
        sol.ok() && sol.mutators[x] == [1, 2, 3] && sol.status[tr.key("Y")] == Status::Bound,
        "prod: issues={:?} mutators={:?}",
        sol.issues,
        sol.mutators[x]
    );
    let (tr, sol) = solve(&mut m, &act("repo:dummy"));
    assert!(
        sol.ok() && sol.mutators[x] == [1, 3] && sol.status[tr.key("Y")] == Status::Unreached,
        "dummy: issues={:?} mutators={:?}",
        sol.issues,
        sol.mutators[x]
    );
    let (_, sol) = solve(&mut m, &act(""));
    assert!(
        sol.issues.len() == 1
            && sol.issues[0].kind == IssueKind::UndeterminedMutator
            && sol.issues[0].axis == Some(0),
        "unset axis: {:?}",
        sol.issues
    );

    // a mutator whose key has no definition under the activation
    let mut m = model(
        "X",
        "",
        vec![def("x", "X", "repo:prod", &[]), mutator("m1", "X", "", &[])],
    );
    m.declare("repo", &["dummy"]);
    let (_, sol) = solve(&mut m, &act("repo:dummy"));
    assert!(
        sol.issues.len() == 1 && sol.issues[0].kind == IssueKind::MutatorWithoutDefinition,
        "mutator without a definition: {:?}",
        sol.issues
    );
}

// A set element or a mutator on an unset axis fails only when its key is reached. Upstream refuses
// such a module wherever the binding is.
#[test]
fn unreached_bindings_are_not_examined() {
    let mut m = model(
        "R",
        "S",
        vec![
            def("r", "R", "", &[]),
            elem("e", "S", "repo:prod", &[]),
            def("u", "U", "", &[]),
            mutator("mu", "U", "repo:prod", &[]),
            // an outright conflict, unreached as well
            def("c1", "C", "", &[]),
            def("c2", "C", "", &[]),
        ],
    );
    let (tr, sol) = solve(&mut m, &act(""));
    assert!(sol.ok(), "unreached keys were examined: {}", kinds(&sol));
    let sa = tr.activation(&act("")).expect("the activation fits");
    assert!(
        upstream_module_wide_failure(&m, &tr, &sa),
        "the model was meant to be one that upstream refuses"
    );
}

#[test]
fn provided_fallback_and_missing() {
    // A depends on B and C; nothing binds B or C
    let m = model("A", "", vec![def("a", "A", "", &["B", "C"])]);
    let tr = m.translate().expect("the model translates");
    let p = tr.problem().clone();
    let (a, b, c) = (tr.key("A"), tr.key("B"), tr.key("C"));
    // one more key, standing for B in an enclosing scope
    let outer = p.keys;

    let compile = |modify: &dyn Fn(&mut Problem)| -> Solution {
        let mut q = p.clone();
        q.keys += 1;
        q.is_set.push(false);
        q.provided.push(false);
        q.fallback.push(None);
        modify(&mut q);
        let cp = Compiled::new(q).expect("the problem is valid");
        cp.solve(&[]).expect("the activation is valid")
    };

    let sol = compile(&|_| {});
    assert!(
        sol.issues.len() == 2
            && sol.issues[0].kind == IssueKind::Missing
            && sol.issues[0].key == b
            && sol.issues[1].key == c,
        "both unbound: {:?}",
        sol.issues
    );
    // a failed key is recorded and the others are still resolved
    assert!(
        sol.status[a] == Status::Bound && sol.status[b] == Status::Failed,
        "statuses: {:?}",
        sol.status
    );
    assert_eq!(sol.path(c), [a, c], "path to C");

    let sol = compile(&|q| {
        q.provided[b] = true;
        q.provided[c] = true;
    });
    assert!(
        sol.ok() && sol.status[b] == Status::Imported && sol.order == [b, c, a],
        "provided: issues={:?} status={:?} order={:?}",
        sol.issues,
        sol.status,
        sol.order
    );

    // B falls back to the outer key, which is provided there; C stays unbound
    let sol = compile(&|q| {
        q.fallback[b] = Some(outer);
        q.provided[outer] = true;
    });
    assert!(
        sol.issues.len() == 1
            && sol.issues[0].key == c
            && sol.status[b] == Status::Delegated
            && sol.status[outer] == Status::Imported,
        "fallback: issues={:?} status={:?}",
        sol.issues,
        sol.status
    );
    // a fallback is used only when nothing binds the key here
    let mut q = p.clone();
    q.bindings.push(Binding {
        key: b,
        kind: Kind::Define,
        tags: Vec::new(),
        deps: Vec::new(),
    });
    q.fallback[b] = Some(c);
    let cp = Compiled::new(q).expect("the problem is valid");
    let sol = cp.solve(&[]).expect("the activation is valid");
    assert_eq!(sol.status[b], Status::Bound, "a bound key delegated");
}

#[test]
fn cycle() {
    let mut m = model(
        "A",
        "",
        vec![
            def("a", "A", "", &["B"]),
            def("b", "B", "", &["C"]),
            def("c1", "C", "x:1", &["A"]),
            def("c2", "C", "x:2", &[]),
        ],
    );
    let (tr, sol) = solve(&mut m, &act("x:1"));
    assert!(
        sol.issues.len() == 1 && sol.issues[0].kind == IssueKind::Cycle,
        "expected one cycle, got {:?}",
        sol.issues
    );
    assert_eq!(sol.issues[0].cycle, [tr.key("A"), tr.key("B"), tr.key("C")]);
    // the cycle exists only under x:1
    let (_, sol) = solve(&mut m, &act("x:2"));
    assert!(sol.ok(), "no cycle under x:2, got {:?}", sol.issues);
    // a key that depends on itself
    let (_, sol) = solve(
        &mut model("A", "", vec![def("a", "A", "", &["A"])]),
        &act(""),
    );
    assert!(
        sol.issues.len() == 1 && sol.issues[0].kind == IssueKind::Cycle,
        "self-dependency: {:?}",
        sol.issues
    );
}

#[test]
fn undetermined_selection_is_reported() {
    let mut m = model("T", "", vec![def("only", "T", "repo:prod", &[])]);
    let (_, sol) = solve(&mut m, &act(""));
    assert!(
        sol.ok() && sol.undetermined == [0],
        "issues={:?} undetermined={:?}",
        sol.issues,
        sol.undetermined
    );
    let (_, sol) = solve(&mut m, &act("repo:prod"));
    assert!(
        sol.undetermined.is_empty(),
        "a satisfied binding reported as undetermined: {:?}",
        sol.undetermined
    );
}

// Go's version also refuses a binding of an unknown kind and a negative choice: neither can be
// expressed with these types.
#[test]
fn compile_rejects_malformed_problems() {
    let base = || Problem {
        axes: vec![2],
        keys: 2,
        bindings: Vec::new(),
        is_set: vec![false, true],
        provided: vec![false, false],
        fallback: vec![None, None],
        roots: Vec::new(),
    };
    let binding = |key: usize, kind: Kind, tags: Vec<Point>, deps: Vec<usize>| Binding {
        key,
        kind,
        tags,
        deps,
    };
    let pt = |axis, choice| Point { axis, choice };
    type Modify = Box<dyn Fn(&mut Problem)>;
    type Matches = fn(&Defect) -> bool;
    let bad: Vec<(&str, Modify, Matches)> = vec![
        (
            "per-key vector length",
            Box::new(|p| p.is_set.truncate(1)),
            |d| matches!(d, Defect::PerKeyLength { .. }),
        ),
        ("axis without choices", Box::new(|p| p.axes[0] = 0), |d| {
            matches!(d, Defect::AxisWithoutChoices { axis: 0 })
        }),
        (
            "binding key",
            Box::new(move |p| p.bindings = vec![binding(5, Kind::Define, vec![], vec![])]),
            |d| matches!(d, Defect::InvalidBindingKey { binding: 0, key: 5 }),
        ),
        (
            "tag axis",
            Box::new(move |p| p.bindings = vec![binding(0, Kind::Define, vec![pt(3, 0)], vec![])]),
            |d| matches!(d, Defect::InvalidTag { binding: 0, .. }),
        ),
        (
            "tag choice",
            Box::new(move |p| p.bindings = vec![binding(0, Kind::Define, vec![pt(0, 2)], vec![])]),
            |d| matches!(d, Defect::InvalidTag { binding: 0, .. }),
        ),
        (
            "two tags on one axis",
            Box::new(move |p| {
                p.bindings = vec![binding(0, Kind::Define, vec![pt(0, 0), pt(0, 1)], vec![])]
            }),
            |d| {
                matches!(
                    d,
                    Defect::TwoTagsOnAxis {
                        binding: 0,
                        axis: 0
                    }
                )
            },
        ),
        (
            "dependency",
            Box::new(move |p| p.bindings = vec![binding(0, Kind::Define, vec![], vec![9])]),
            |d| matches!(d, Defect::InvalidDependency { binding: 0, key: 9 }),
        ),
        (
            "definition of a set",
            Box::new(move |p| p.bindings = vec![binding(1, Kind::Define, vec![], vec![])]),
            |d| matches!(d, Defect::DefinitionOfSet { binding: 0, key: 1 }),
        ),
        (
            "mutator of a set",
            Box::new(move |p| p.bindings = vec![binding(1, Kind::Mutate, vec![], vec![])]),
            |d| matches!(d, Defect::MutatorOfSet { binding: 0, key: 1 }),
        ),
        (
            "element of a non-set",
            Box::new(move |p| p.bindings = vec![binding(0, Kind::Element, vec![], vec![])]),
            |d| matches!(d, Defect::ElementOfNonSet { binding: 0, key: 0 }),
        ),
        (
            "weak element without target",
            Box::new(move |p| p.bindings = vec![binding(1, Kind::WeakElement, vec![], vec![])]),
            |d| matches!(d, Defect::WeakElementTarget { binding: 0 }),
        ),
        (
            "weak element with two targets",
            Box::new(move |p| p.bindings = vec![binding(1, Kind::WeakElement, vec![], vec![0, 1])]),
            |d| matches!(d, Defect::WeakElementTarget { binding: 0 }),
        ),
        ("root", Box::new(|p| p.roots = vec![2]), |d| {
            matches!(d, Defect::InvalidRoot { root: 2 })
        }),
        (
            "fallback to itself",
            Box::new(|p| p.fallback[0] = Some(0)),
            |d| {
                matches!(
                    d,
                    Defect::InvalidFallback {
                        key: 0,
                        fallback: 0
                    }
                )
            },
        ),
        (
            "fallback out of range",
            Box::new(|p| p.fallback[0] = Some(7)),
            |d| {
                matches!(
                    d,
                    Defect::InvalidFallback {
                        key: 0,
                        fallback: 7
                    }
                )
            },
        ),
    ];
    assert!(Compiled::new(base()).is_ok(), "the base problem is valid");
    for (name, modify, matches) in &bad {
        let mut p = base();
        modify(&mut p);
        match Compiled::new(p) {
            Ok(_) => panic!("{name}: accepted"),
            Err(e) => assert!(
                e.defects().len() == 1 && matches(&e.defects()[0]),
                "{name}: {:?}",
                e.defects()
            ),
        }
    }
    // every defect is reported, not only the first
    let mut p = base();
    p.roots = vec![2];
    p.fallback[0] = Some(0);
    let e = Compiled::new(p).expect_err("two defects");
    assert_eq!(e.defects().len(), 2, "{e}");

    let c = Compiled::new(base()).expect("the base problem is valid");
    let short: &[Option<usize>] = &[];
    assert!(matches!(
        c.solve(short).expect_err("too short").defects(),
        [Defect::ActivationLength {
            activation: 0,
            axes: 1
        }]
    ));
    assert!(matches!(
        c.solve(&[Some(2)])
            .expect_err("choice out of range")
            .defects(),
        [Defect::InvalidChoice { axis: 0, choice: 2 }]
    ));
}

// Order lists every key after its dependencies, and solving twice gives the same solution.
#[test]
fn order_is_topological_and_deterministic() {
    let mut r = Rng::new(1);
    let options = GenOptions {
        sets: true,
        mutators: true,
        max_keys: 10,
        max_axes: 4,
    };
    for i in 0..3000 {
        let m = generate(&mut r, &format!("m{i}"), &options);
        let tr = m.translate().expect("a generated model translates");
        let p = tr.problem();
        for a in m.activations(false) {
            let sa = tr.activation(&a).expect("the activation fits");
            let sol = tr.compiled.solve(&sa).expect("the activation is valid");
            let again = tr.compiled.solve(&sa).expect("the activation is valid");
            assert_eq!(sol, again, "model {i}: two runs differ");
            if !sol.ok() {
                continue;
            }
            let pos: HashMap<usize, usize> =
                sol.order.iter().enumerate().map(|(j, &k)| (k, j)).collect();
            for &k in &sol.order {
                let selected = sol.def[k]
                    .iter()
                    .chain(&sol.mutators[k])
                    .chain(&sol.members[k]);
                for &b in selected {
                    for &d in &p.bindings[b].deps {
                        assert!(
                            pos.get(&d).is_some_and(|&at| at < pos[&k]),
                            "model {i} under {a:?}: {} is ordered before its dependency {}\n{}",
                            tr.keys[k],
                            tr.keys[d],
                            m.protocol()
                        );
                    }
                }
            }
        }
    }
}

// A plan that succeeds under a partial activation survives every completion of it: no key gets
// another binding and nothing new is reached. The only possible change is that a definition which
// was the sole candidate while one of its axes was unset disappears.
#[test]
fn completions_preserve_a_successful_plan() {
    let mut r = Rng::new(99);
    let options = GenOptions {
        sets: true,
        mutators: true,
        max_keys: 6,
        max_axes: 3,
    };
    let (mut checked, mut identical, mut shrunk) = (0, 0, 0);
    for i in 0..4000 {
        let m = generate(&mut r, &format!("m{i}"), &options);
        let tr = m.translate().expect("a generated model translates");
        let complete = m.activations(false);
        for a in m.activations(true) {
            if a.len() == m.axes.len() {
                continue;
            }
            let sa = tr.activation(&a).expect("the activation fits");
            let base = tr.compiled.solve(&sa).expect("the activation is valid");
            if !base.ok() {
                continue;
            }
            for c in &complete {
                if !a.iter().all(|(ax, v)| c.get(ax) == Some(v)) {
                    continue;
                }
                checked += 1;
                let sc = tr.activation(c).expect("the activation fits");
                let got = tr.compiled.solve(&sc).expect("the activation is valid");
                let mut same = true;
                for is in &got.issues {
                    // the only admissible change: a key lost its sole, undetermined definition
                    let admissible = is.kind == IssueKind::Missing
                        && base.def[is.key].is_some_and(|d| base.undetermined.contains(&d));
                    assert!(
                        admissible,
                        "model {i}: the plan under {a:?} succeeds, under {c:?} there is {} for {}\n{}",
                        is.kind,
                        tr.keys[is.key],
                        m.protocol()
                    );
                    same = false;
                }
                for k in 0..got.status.len() {
                    if got.status[k] != Status::Bound {
                        continue;
                    }
                    assert!(
                        base.status[k] == Status::Bound
                            && got.def[k] == base.def[k]
                            && got.mutators[k] == base.mutators[k]
                            && got.members[k] == base.members[k],
                        "model {i}: key {} is resolved differently under {a:?} and under its completion {c:?}\n{}",
                        tr.keys[k],
                        m.protocol()
                    );
                }
                if same {
                    identical += 1;
                } else {
                    shrunk += 1;
                }
            }
        }
    }
    assert!(
        checked >= 5000 && shrunk > 0,
        "the test lost its subject: {checked} pairs checked, {shrunk} with a lost binding"
    );
    eprintln!(
        "{checked} (successful partial plan, completion) pairs: {identical} identical, {shrunk} lost a definition that was selected with an unset axis"
    );
}
