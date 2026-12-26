//! The recorded answers of Scala distage, replayed through the planner: a model becomes a real
//! module, and the plan that comes back is compared with the recorded line.
//!
//! The tests of the solver replay the same answers on problems of the solver. Here the path is
//! the one an application takes: bindings, keys and axes of the library, `plan`, and the steps
//! of the plan.

use super::rig::{Rig, RigModule, activation, label, rig_module};
use crate::axis::Activation;
use crate::error::Error;
use crate::issue::IssueKind;
use crate::key::DIKey;
use crate::plan::{Plan, StepKind};
use crate::planner;
use crate::solver::tests::conformance::{
    Translation, activation_text, parse_corpus, upstream_module_wide_failure, upstream_view,
};
use crate::solver::tests::support::corpus_text;

fn name(key: &DIKey) -> &str {
    key.name().expect("every key of a rig module is named")
}

/// A plan printed the way the oracle prints an upstream plan.
fn view(plan: &Plan) -> String {
    let (mut calls, mut sets, mut imports) = (Vec::new(), Vec::new(), Vec::new());
    for step in plan.steps() {
        let key = name(step.key());
        match step.kind() {
            StepKind::Import => imports.push(key.to_string()),
            StepKind::Set => {
                let mut ids: Vec<&str> = step.elements().iter().map(label).collect();
                ids.sort_unstable();
                sets.push(format!("{key}=[{}]", ids.join("+")));
            }
            StepKind::Make => {
                let mut ids: Vec<&str> = step
                    .binding()
                    .into_iter()
                    .chain(step.modifications())
                    .map(label)
                    .collect();
                ids.sort_unstable();
                calls.push(format!("{key}={}", ids.join("+")));
            }
            other => panic!("a rig module has no step of the kind {other}"),
        }
    }
    calls.sort();
    sets.sort();
    imports.sort();
    format!(
        "OK calls={} sets={} imports={}",
        calls.join(";"),
        sets.join(";"),
        imports.join(",")
    )
}

/// What the planner answers for a module under an activation, in the form of the recording.
/// Upstream turns a reached key without a binding into an import and still returns a plan; here
/// that is a planning error, so the plan is asked for again with those keys provided.
fn answer(rig: &RigModule, activation: &Activation) -> String {
    match planner::plan(&rig.module, activation, &rig.roots, &|_| false) {
        Ok(plan) => view(&plan),
        Err(Error::Planning(error)) => {
            if error
                .issues
                .iter()
                .any(|issue| issue.kind != IssueKind::MissingBinding)
            {
                return "ERR".to_string();
            }
            let missing: Vec<&DIKey> = error.issues.iter().map(|issue| &issue.key).collect();
            let plan = planner::plan(&rig.module, activation, &rig.roots, &|key| {
                missing.contains(&key)
            })
            .unwrap_or_else(|error| {
                panic!("with the missing keys provided, planning fails: {error}")
            });
            view(&plan)
        }
        Err(other) => panic!("planning a rig module fails otherwise: {other}"),
    }
}

/// Replays a corpus and returns the number of its cases. Every answer of the planner must be the
/// answer of the solver on the translated problem, whose agreement with the recording the tests
/// of the solver assert; and it must be the recorded answer itself, except where upstream refuses
/// a module as a whole for a set element or a modification on an unset axis.
fn replay(file: &str) -> usize {
    let corpus = parse_corpus(&corpus_text(file)).unwrap_or_else(|error| panic!("{file}: {error}"));
    let rig = Rig::new();
    let modules: Vec<RigModule> = corpus
        .models
        .iter()
        .map(|model| rig_module(model, &rig, false))
        .collect();
    let problems: Vec<Translation> = corpus
        .models
        .iter()
        .map(|model| {
            model
                .translate()
                .unwrap_or_else(|error| panic!("model {}: {error}", model.id))
        })
        .collect();
    for case in &corpus.cases {
        let (model, problem) = (&corpus.models[case.model], &problems[case.model]);
        let context = || {
            format!(
                "{file}: model {} under {{{}}}",
                model.id,
                activation_text(&case.activation)
            )
        };
        let here = answer(&modules[case.model], &activation(&case.activation));

        let point = problem
            .activation(&case.activation)
            .unwrap_or_else(|error| panic!("{}: {error}", context()));
        let solution = problem
            .compiled
            .solve(&point)
            .unwrap_or_else(|error| panic!("{}: {error}", context()));
        let solver = upstream_view(model, problem, &solution);
        assert_eq!(
            here,
            solver,
            "{}: the planner and the solver differ\n{}",
            context(),
            model.protocol()
        );

        let designed =
            case.upstream == "ERR" && upstream_module_wide_failure(model, problem, &point);
        assert!(
            here == case.upstream || designed,
            "{}\n  upstream: {}\n  here:     {here}\n{}",
            context(),
            case.upstream,
            model.protocol()
        );
    }
    assert_eq!(rig.ops(), 0, "planning ran a provider");
    corpus.cases.len()
}

/// The size below which a corpus has lost its cases.
const CASES_AT_LEAST: usize = 50_000;

#[test]
fn the_planner_answers_as_distage_does() {
    assert!(replay("distage-1.2.25.txt.gz") > CASES_AT_LEAST);
}

#[test]
fn the_planner_answers_as_distage_does_on_references() {
    assert!(replay("distage-1.2.25-references.txt.gz") > CASES_AT_LEAST);
}
