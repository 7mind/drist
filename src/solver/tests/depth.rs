//! Problems far deeper than a thread's stack would allow a recursive walk to go.

use super::super::{Binding, Compiled, IssueKind, Kind, Problem, Status, VerifyOptions};

const KEYS: usize = 200_000;

fn problem(keys: usize, is_set: Vec<bool>, bindings: Vec<Binding>) -> Compiled {
    Compiled::new(Problem {
        axes: vec![2],
        keys,
        bindings,
        is_set,
        provided: vec![false; keys],
        fallback: vec![None; keys],
        roots: vec![0],
    })
    .expect("the problem is valid")
}

fn define(key: usize, deps: Vec<usize>) -> Binding {
    Binding {
        key,
        kind: Kind::Define,
        tags: Vec::new(),
        deps,
    }
}

fn options() -> VerifyOptions {
    VerifyOptions {
        excluded: Vec::new(),
        budget: 0,
        keep_all_findings: false,
    }
}

/// Key k depends on key k + 1; with `closed`, the last key depends on the first.
fn chain(closed: bool) -> Compiled {
    let bindings = (0..KEYS)
        .map(|k| {
            let next = k + 1;
            let deps = if next < KEYS {
                vec![next]
            } else if closed {
                vec![0]
            } else {
                Vec::new()
            };
            define(k, deps)
        })
        .collect();
    problem(KEYS, vec![false; KEYS], bindings)
}

#[test]
fn a_long_chain_solves_and_verifies() {
    let c = chain(false);
    let sol = c.solve(&[None]).expect("a valid activation");
    assert!(sol.ok(), "{:?}", &sol.issues[..1]);
    assert_eq!(sol.order.len(), KEYS);
    assert_eq!(sol.order[0], KEYS - 1, "the last key comes first");
    assert_eq!(sol.path(KEYS - 1).len(), KEYS);
    let v = c.verify(&options()).expect("valid options");
    assert!(v.ok(), "{:?}", v.findings);
    assert!(v.reached.iter().all(|&r| r));
}

#[test]
fn a_set_with_many_elements_solves_and_verifies() {
    // key 0 is the set; element e refers to key e + 1, which depends on key e + 2
    let keys = KEYS + 2;
    let mut is_set = vec![false; keys];
    is_set[0] = true;
    let mut bindings: Vec<Binding> = (1..=KEYS)
        .map(|k| Binding {
            key: 0,
            kind: Kind::Element,
            tags: Vec::new(),
            deps: vec![k],
        })
        .collect();
    bindings.extend((1..keys).map(|k| {
        define(
            k,
            if k + 1 < keys {
                vec![k + 1]
            } else {
                Vec::new()
            },
        )
    }));
    let c = problem(keys, is_set, bindings);
    let sol = c.solve(&[None]).expect("a valid activation");
    assert!(sol.ok(), "{:?}", &sol.issues[..1]);
    assert_eq!(sol.members[0].len(), KEYS);
    assert_eq!(sol.status[0], Status::Bound);
    let v = c.verify(&options()).expect("valid options");
    assert!(v.ok(), "{:?}", v.findings);
}

#[test]
fn a_long_cycle_is_one_issue() {
    let c = chain(true);
    let sol = c.solve(&[None]).expect("a valid activation");
    assert_eq!(sol.issues.len(), 1);
    assert_eq!(sol.issues[0].kind, IssueKind::Cycle);
    assert_eq!(sol.issues[0].cycle.len(), KEYS);
    let v = c.verify(&options()).expect("valid options");
    assert_eq!(
        v.findings.len(),
        1,
        "{:?}",
        v.findings.first().map(|f| f.issue.kind)
    );
    assert_eq!(v.findings[0].issue.kind, IssueKind::Cycle);
    assert_eq!(v.findings[0].issue.cycle.len(), KEYS);
}
