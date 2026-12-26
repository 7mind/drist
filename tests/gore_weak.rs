//! Weak set elements, after the weak reference tests of the Go port: an element that refers to
//! a component only where something else needs it.

#[macro_use]
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drist::{
    DIKey, Injector, IssueKind, Locator, Module, Roots, Set, StepKind, Subcontext, make,
    make_subcontext, many, modify, module,
};
use support::gore::*;
use support::{Repo, World};

struct Item {
    id: String,
}

fn produce(
    module: &Module,
    activation: impl Into<drist::Activation>,
    roots: impl Into<Roots>,
) -> Locator {
    let injector = Injector::new();
    let plan = injector
        .plan(module, activation, roots)
        .unwrap_or_else(|e| panic!("planning failed: {e}"));
    injector
        .produce(&plan)
        .unwrap_or_else(|e| panic!("provisioning failed: {e}"))
}

fn same(a: &[Arc<Item>], b: &[&Arc<Item>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
}

/// Like upstream's "properly handle weak references", with an extra root and a modification,
/// so the set must wait for the final component.
#[test]
fn weak_set_membership() {
    let first = Arc::new(Item {
        id: "first".to_string(),
    });
    let last = Arc::new(Item {
        id: "last".to_string(),
    });
    let set = DIKey::of::<Set<Item>>();
    let target = DIKey::named::<Item>("optional");
    let made = Arc::new(AtomicUsize::new(0));
    let released = Arc::new(AtomicUsize::new(0));
    let (made_by, released_by) = (Arc::clone(&made), Arc::clone(&released));
    let m = module![
        many::<Item>()
            .add_value(Arc::clone(&first))
            .weak_named::<Item, _>("optional")
            .add_ref_named::<Item, _>("last"),
        make::<Item>().named("last").from_value(Arc::clone(&last)),
        make::<Item>().named("optional").from_resource(
            move || {
                made_by.fetch_add(1, Ordering::SeqCst);
                Item {
                    id: "original".to_string(),
                }
            },
            move |_: &Item| {
                released_by.fetch_add(1, Ordering::SeqCst);
            },
        ),
        modify::<Item>().named("optional").by(|x: &Item| Item {
            id: format!("{}!", x.id)
        }),
    ];
    let without = produce(&m, (), set.clone());
    let got = without.get::<Set<Item>>().expect("the root");
    assert!(same(&got, &[&first, &last]), "set alone");
    assert_eq!(made.load(Ordering::SeqCst), 0, "set alone");
    let step = without.plan().step(&set).expect("the step of the set");
    assert_eq!(step.elements().len(), 2);
    assert!(
        !step.dependencies().contains(&target),
        "a pruned reference remains in the plan"
    );
    drop(got);
    without.close().expect("nothing fails");

    for roots in [[set.clone(), target.clone()], [target.clone(), set.clone()]] {
        made.store(0, Ordering::SeqCst);
        released.store(0, Ordering::SeqCst);
        let locator = produce(&m, (), roots);
        let x = locator.get_named::<Item>("optional").expect("a root");
        assert_eq!(x.id, "original!");
        let got = locator.get::<Set<Item>>().expect("a root");
        assert!(same(&got, &[&first, &x, &last]), "set and target");
        assert_eq!(made.load(Ordering::SeqCst), 1);
        let step = locator.plan().step(&set).expect("the step of the set");
        assert_eq!(step.elements().len(), 3);
        assert!(
            step.dependencies().contains(&target),
            "a retained reference is missing from the plan"
        );
        drop((x, got));
        locator.close().expect("nothing fails");
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }
}

/// Upstream's verifier tests: missing, named and tagged weak references are still weak.
#[test]
fn weak_does_not_require_a_binding() {
    let set = DIKey::named::<Set<String>>("checks");
    let m = module![
        many::<String>()
            .weak_named::<String, _>("missing")
            .tagged(Repo::Prod)
            .weak_named::<String, _>("conflict")
            .named("checks"),
        bind("conflict", &[]),
        bind("conflict", &[]),
    ];
    let injector = Injector::new();
    let report = injector.verify(&m, set.clone());
    assert!(report.ok(), "{report}");
    let issues = plan_issues(&m, (), set.clone());
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::UnsetAxis);
    let locator = produce(&m, Repo::Prod, set.clone());
    let got = locator
        .get_named::<Set<String>>("checks")
        .expect("the root");
    assert!(got.is_empty(), "{got:?}");
    let issues = plan_issues(&m, Repo::Prod, Roots::keys_of([set, s("conflict")]));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::ConflictingBindings);
}

#[test]
fn weak_only_retains_bindings_of_its_scope() {
    let parent = produce(
        &module![make::<String>().from_value("parent".to_string())],
        (),
        Roots::of::<String>(),
    );
    let inner = module![many::<String>().weak::<String, _>()];
    let (xs, x) = Injector::inherit(&parent)
        .run(&inner, (), |xs: &Set<String>, x: &String| {
            (xs.len(), x.clone())
        })
        .expect("the parent has the string");
    assert_eq!(
        (xs, x.as_str()),
        (0, "parent"),
        "a weak element from the parent"
    );

    let inner = module![
        inner,
        make::<String>()
            .tagged(Repo::Dummy)
            .from_value("inner".to_string())
    ];
    let outer = module![
        make::<String>().from_value("outer".to_string()),
        make_subcontext::<Set<String>>(inner).extract_with(|xs: Arc<Set<String>>, _: &String| xs),
    ];
    for (choice, want) in [(Repo::Dummy, vec!["inner"]), (Repo::Prod, vec![])] {
        let locator = produce(&outer, choice, Roots::of::<Subcontext<Set<String>>>());
        let sub = locator.get::<Subcontext<Set<String>>>().expect("the root");
        let got: Vec<String> = sub
            .run(|xs| xs.iter().map(|x| x.to_string()).collect())
            .expect("a run needs nothing from outside");
        assert_eq!(got, want, "{choice:?}");
        drop(sub);
        locator.close().expect("nothing fails");
    }
    parent.close().expect("nothing fails");
}

/// A set that can hold another set, so that two sets can refer to each other.
trait Thing: Send + Sync {}
interface_by_hand!(Thing);
impl Thing for Set<dyn Thing> {}

#[test]
fn weak_references_cannot_retain_each_other() {
    let a = DIKey::named::<Set<dyn Thing>>("a");
    let b = DIKey::named::<Set<dyn Thing>>("b");
    let m = module![
        many::<dyn Thing>()
            .named("a")
            .weak_named::<Set<dyn Thing>, _>("b"),
        many::<dyn Thing>()
            .named("b")
            .weak_named::<Set<dyn Thing>, _>("a"),
    ];
    for key in [&a, &b] {
        let p = must_plan(&m, (), key.clone());
        assert!(
            p.steps().len() == 1 && p.steps()[0].elements().is_empty(),
            "a weak edge retained its target:\n{p}"
        );
        assert_eq!(p.steps()[0].kind(), StepKind::Set);
        let r = Injector::new().verify(&m, key.clone());
        assert!(r.ok(), "{r}");
    }
    let issues = plan_issues(&m, (), Roots::keys_of([a.clone(), b.clone()]));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::DependencyCycle);
    let r = Injector::new().verify(&m, Roots::keys_of([a, b]));
    assert_eq!(r.failures.len(), 1, "{r}");
    assert_eq!(r.failures[0].issue.kind, IssueKind::DependencyCycle);
}

#[test]
fn weak_cycle_needs_an_independent_path_under_the_same_activation() {
    let set = DIKey::of::<Set<String>>();
    let m = module![
        many::<String>()
            .weak_named::<String, _>("route")
            .tagged(World::Real),
        make::<String>()
            .named("route")
            .from(|_: &Set<String>| "route".to_string()),
        make::<i32>()
            .tagged(Repo::Prod)
            .from_value(1)
            .add_dependency_named::<String>("route"),
        make::<i32>().tagged(Repo::Dummy).from_value(2),
    ];
    let roots = Roots::keys_of([set, DIKey::of::<i32>()]);
    must_plan(&m, (World::Real, Repo::Dummy), &roots);
    must_plan(&m, (World::Mock, Repo::Prod), &roots);
    let issues = plan_issues(&m, (World::Real, Repo::Prod), &roots);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::DependencyCycle);
    assert_eq!(issues[0].bindings.len(), 2, "{issues:?}");
    let injector = Injector::new();
    let r = injector.verify(&m, &roots);
    assert_eq!(r.failures.len(), 1, "{r}");
    assert_eq!(r.failures[0].issue.kind, IssueKind::DependencyCycle);
    assert_eq!(r.failures[0].under.choices().len(), 2, "{r}");
    let r = injector.verify_with(
        &m,
        &roots,
        &drist::Verify::new().exclude((World::Real, Repo::Prod)),
    );
    assert!(r.ok(), "{r}");
}
