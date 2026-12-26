//! The recorded answers of Scala distage, replayed against the solver.

use super::super::{IssueKind, VerifyOptions, complete};
use super::conformance::{
    Corpus, Translation, activation_text, parse_corpus, upstream_module_wide_failure, upstream_view,
};
use super::support::{corpus_plain, corpus_text};

const ORACLE: &str = "oracle: io.7mind.izumi:distage-core_2.13:1.2.25";

#[derive(Debug, PartialEq, Eq)]
struct Counts {
    models: usize,
    cases: usize,
    partial: usize,
    upstream_refuses: usize,
    agree: usize,
    module_wide: usize,
    mismatches: usize,
}

/// Replays every recorded question. A case agrees when the solver's answer, printed the way the
/// oracle prints an upstream plan, equals the recorded line. The one designed exception is
/// counted separately and must be the only kind of difference: upstream refuses a module that has
/// a set element or a mutator on an unset axis anywhere, this port only when the key is reached.
fn replay(corpus: &Corpus) -> (Counts, Vec<String>) {
    const SHOWN: usize = 5;
    let translations: Vec<Translation> = corpus
        .models
        .iter()
        .map(|m| {
            m.translate()
                .unwrap_or_else(|e| panic!("model {}: {e}", m.id))
        })
        .collect();
    let mut counts = Counts {
        models: corpus.models.len(),
        cases: corpus.cases.len(),
        partial: 0,
        upstream_refuses: 0,
        agree: 0,
        module_wide: 0,
        mismatches: 0,
    };
    let mut shown = Vec::new();
    for case in &corpus.cases {
        let m = &corpus.models[case.model];
        let tr = &translations[case.model];
        let act = tr
            .activation(&case.activation)
            .unwrap_or_else(|e| panic!("model {} {}: {e}", m.id, case.act_id));
        if !complete(&act) {
            counts.partial += 1;
        }
        if case.upstream == "ERR" {
            counts.upstream_refuses += 1;
        }
        let sol = tr
            .compiled
            .solve(&act)
            .unwrap_or_else(|e| panic!("model {} {}: {e}", m.id, case.act_id));
        let got = upstream_view(m, tr, &sol);
        if got == case.upstream {
            counts.agree += 1;
        } else if case.upstream == "ERR" && upstream_module_wide_failure(m, tr, &act) {
            counts.module_wide += 1;
        } else {
            counts.mismatches += 1;
            if shown.len() < SHOWN {
                shown.push(format!(
                    "model {} under {{{}}}\n  upstream: {}\n  here:     {got}\n{}",
                    m.id,
                    activation_text(&case.activation),
                    case.upstream,
                    m.protocol()
                ));
            }
        }
    }
    (counts, shown)
}

fn check(file: &str, expected: Counts) {
    let corpus = parse_corpus(&corpus_text(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    assert!(
        corpus.header.iter().any(|h| h == ORACLE),
        "{file}: {:?}",
        corpus.header
    );
    let (counts, shown) = replay(&corpus);
    assert_eq!(
        counts,
        expected,
        "{file}; the first differences:\n{}",
        shown.join("\n")
    );
}

#[test]
fn solver_matches_upstream() {
    check(
        "distage-1.2.25.txt.gz",
        Counts {
            models: 4000,
            cases: 56459,
            partial: 39184,
            upstream_refuses: 26160,
            agree: 52885,
            module_wide: 3574,
            mismatches: 0,
        },
    );
}

/// Sets whose elements are references to other keys, weak and not.
#[test]
fn solver_matches_upstream_for_references() {
    check(
        "distage-1.2.25-references.txt.gz",
        Counts {
            models: 3000,
            cases: 51535,
            partial: 35128,
            upstream_refuses: 30238,
            agree: 46343,
            module_wide: 5192,
            mismatches: 0,
        },
    );
}

/// The four modules on which the upstream verifier and the upstream planner disagree. This solver
/// plans as the upstream planner, and its verifier follows the planner: it fails the first two
/// modules, which the upstream verifier passes, and passes the third, which the upstream verifier
/// fails.
#[test]
fn upstream_verifier_repro() {
    let text = format!(
        "== INPUT\n{}== OUTPUT\n{}",
        corpus_plain("verifier-repro.in"),
        corpus_plain("verifier-repro.out")
    );
    let mut corpus = parse_corpus(&text).expect("the repro parses");
    // A choice that only an activation mentions is a choice of the axis: the planner of upstream
    // selects the default under repo:dummy in the third module.
    for case in &corpus.cases {
        let m = &mut corpus.models[case.model];
        for (axis, value) in &case.activation {
            m.declare(axis, &[value]);
        }
    }
    let (counts, shown) = replay(&corpus);
    assert_eq!(counts.agree, counts.cases, "{}", shown.join("\n"));
    assert_eq!(counts.cases, 9);

    // model, the verdict: (issue kind, key name, cube by axis name, regions) per finding, unused
    struct Expected {
        model: &'static str,
        findings: Vec<(IssueKind, &'static str, &'static str, usize)>,
        unused: &'static str,
    }
    let expected = [
        Expected {
            model: "r1",
            findings: vec![(IssueKind::Missing, "k0", "x0:v1 x2:v0", 1)],
            unused: "",
        },
        Expected {
            model: "r2",
            findings: vec![(IssueKind::Missing, "k4", "x0:v0 x1:v0", 2)],
            unused: "",
        },
        Expected {
            model: "r3",
            findings: vec![],
            unused: "",
        },
        Expected {
            model: "r4",
            findings: vec![],
            unused: "",
        },
    ];
    for (m, want) in corpus.models.iter().zip(&expected) {
        assert_eq!(m.id, want.model);
        let tr = m.translate().expect("the model translates");
        let v = tr
            .compiled
            .verify(&VerifyOptions {
                excluded: Vec::new(),
                budget: 0,
                keep_all_findings: false,
            })
            .expect("valid options");
        assert!(!v.incomplete, "{}", m.id);
        let findings: Vec<(IssueKind, String, String, usize)> = v
            .findings
            .iter()
            .map(|f| {
                let cube: Vec<String> = f
                    .cube
                    .iter()
                    .enumerate()
                    .filter_map(|(axis, ch)| {
                        ch.map(|c| format!("{}:{}", tr.axes[axis], m.axes[&tr.axes[axis]][c]))
                    })
                    .collect();
                (
                    f.issue.kind,
                    tr.keys[f.issue.key].clone(),
                    cube.join(" "),
                    f.regions,
                )
            })
            .collect();
        let want_findings: Vec<(IssueKind, String, String, usize)> = want
            .findings
            .iter()
            .map(|&(k, key, cube, regions)| (k, key.to_string(), cube.to_string(), regions))
            .collect();
        assert_eq!(findings, want_findings, "{}", m.id);
        let unused: Vec<&str> = v.unused.iter().map(|&b| m.binds[b].id.as_str()).collect();
        assert_eq!(unused.join(" "), want.unused, "{}", m.id);
    }
}
