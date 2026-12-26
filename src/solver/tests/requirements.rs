//! Requirements of the verifier that the other tests hold only on problems too large to verify
//! when they are broken.

use super::super::{Binding, Compiled, Kind, Point, Problem, VerifyOptions};

fn define(key: usize, tags: Vec<Point>, deps: Vec<usize>) -> Binding {
    Binding {
        key,
        kind: Kind::Define,
        tags,
        deps,
    }
}

// "A partial activation that a more general one of the same key covers is dropped": the root r
// needs y and then x; x has a binding for each choice of the axis, so it is examined under the
// empty activation and under both choices; both bindings of x and the binding of y need k. The
// keys are taken in dependency order, x before y, so k is reached under both choices first and
// under the empty activation last, which covers them: k is examined once.
#[test]
fn a_key_is_examined_once_under_an_activation_that_covers_the_others() {
    let (r, x, y, k) = (0, 1, 2, 3);
    let choice = |c| Point { axis: 0, choice: c };
    let problem = Problem {
        axes: vec![2],
        keys: 4,
        bindings: vec![
            define(r, vec![], vec![y, x]),
            define(x, vec![choice(0)], vec![k]),
            define(x, vec![choice(1)], vec![k]),
            define(y, vec![], vec![k]),
            define(k, vec![], vec![]),
        ],
        is_set: vec![false; 4],
        provided: vec![false; 4],
        fallback: vec![None; 4],
        roots: vec![r],
    };
    let compiled = Compiled::new(problem).expect("the problem is valid");
    let verdict = compiled
        .verify(&VerifyOptions {
            excluded: Vec::new(),
            budget: 0,
            keep_all_findings: false,
        })
        .expect("the options are valid");
    assert!(verdict.ok(), "{verdict:?}");
    // r, y and k once; x under the empty activation and under each choice
    assert_eq!(verdict.examined, 6, "{verdict:?}");
}
