//! Verification, after the verification tests of the Go port: failures that depend on the
//! activation, exclusions, provided keys, unused bindings, cycles, refused input, the budget,
//! and a comparison of verification with planning under every activation of random modules.

#[macro_use]
mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use drist::{
    Activation, Axis, Choice, Error, Injector, IssueKind, Module, Roots, Verify, make, module,
};
use support::gore::*;
use support::models::{self, GenOptions, Rng};
use support::{Repo, World};

struct DbConfig;
struct Db;
struct Orders;

fn verified_app() -> Module {
    module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(|_: &Db| -> PgRepo { never() }),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(never::<PgRepo>),
        make::<Db>().from(|_: &DbConfig| -> Db { never() }),
        // the configuration of the database exists only where the scene is managed
        make::<DbConfig>()
            .tagged(Scene::Managed)
            .from(never::<DbConfig>),
        make::<Orders>().from(|_: Arc<dyn Repository>, _: &Logger| -> Orders { never() }),
        make::<Logger>().tagged(World::Real).from(never::<Logger>),
        make::<Logger>().tagged(World::Mock).from(never::<Logger>),
    ]
}

fn names(activation: &Activation) -> Vec<String> {
    choice_names(activation.choices())
}

#[test]
fn verify_finds_an_activation_dependent_failure() {
    let app = verified_app();
    let injector = Injector::new();
    let report = injector.verify(&app, Roots::of::<Orders>());
    assert!(
        !report.ok()
            && report.invalid.is_empty()
            && !report.incomplete
            && report.failures.len() == 1
            && report.unused.is_empty(),
        "report:\n{report}"
    );
    let f = &report.failures[0];
    assert_eq!(f.issue.kind, IssueKind::MissingBinding, "{f}");
    assert_eq!(f.issue.key, drist::DIKey::of::<DbConfig>(), "{f}");
    assert_eq!(names(&f.under), ["repo:prod", "scene:provided"], "{f}");
    assert_eq!(
        f.issue.path,
        [
            drist::DIKey::of::<Orders>(),
            drist::DIKey::of::<dyn Repository>(),
            drist::DIKey::of::<Db>(),
            drist::DIKey::of::<DbConfig>()
        ]
    );
    // the counterexample is complete, and planning under it fails in the way the report says
    assert_eq!(f.counterexample.choices().len(), 3, "{f}");
    for choice in f.under.choices() {
        assert!(f.counterexample.choices().contains(choice), "{f}");
    }
    let issues = plan_issues(&app, &f.counterexample, Roots::of::<Orders>());
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::MissingBinding);
    assert_eq!(issues[0].key, drist::DIKey::of::<DbConfig>());
    // the needing binding is named in the failure
    assert_eq!(f.issue.bindings.len(), 1, "{f}");
    assert_eq!(f.issue.bindings[0].key(), &drist::DIKey::of::<Db>());

    // the report is for people: it names the key, the path and the activations
    let text = report.to_string();
    for fragment in [
        "DbConfig",
        "Orders",
        "dyn Repository",
        "repo:prod",
        "scene:provided",
        "gore_verify.rs",
    ] {
        assert!(
            text.contains(fragment),
            "the report lacks {fragment:?}:\n{text}"
        );
    }
    let failures = report.failures.clone();
    match report.into_result() {
        Err(Error::Verification(carried)) => assert_eq!(carried.failures, failures),
        other => panic!("a verification error expected: {other:?}"),
    }

    // the combination is not one the application runs under: forbid it
    let ok = injector.verify_with(
        &app,
        Roots::of::<Orders>(),
        &Verify::new().exclude((Repo::Prod, Scene::Provided)),
    );
    assert!(ok.ok(), "with the exclusion:\n{ok}");
    assert!(ok.into_result().is_ok());
    // or the surroundings provide the configuration
    let provided = injector.verify_with(
        &app,
        Roots::of::<Orders>(),
        &Verify::new().provided::<DbConfig>(),
    );
    assert!(provided.ok(), "with the key provided:\n{provided}");
    // a root that does not need the database is fine as it is
    let logger = injector.verify(&app, Roots::of::<Logger>());
    assert!(logger.ok(), "another root:\n{logger}");
    // forbidding one choice of an axis alone
    let without_prod = injector.verify_with(
        &app,
        Roots::of::<Orders>(),
        &Verify::new().exclude(Repo::Prod),
    );
    assert!(without_prod.ok(), "without prod:\n{without_prod}");
}

#[test]
fn verify_with_a_parent_locator() {
    let app = verified_app();
    let injector = Injector::new();
    let plan = injector
        .plan(
            &module![make::<DbConfig>().from_value(DbConfig)],
            (),
            Roots::of::<DbConfig>(),
        )
        .expect("a value needs nothing");
    let parent = injector.produce(&plan).expect("a value cannot fail");
    let report = Injector::inherit(&parent).verify(&app, Roots::of::<Orders>());
    assert!(report.ok(), "the parent has the configuration:\n{report}");
}

/// Two bindings that cover each axis but not their product; the verifier of upstream distage
/// 1.2.25 passes this module.
#[test]
fn verify_finds_holes_across_two_axes() {
    let m = module![
        make::<i32>()
            .tagged((Repo::Prod, World::Mock))
            .from_value(1),
        make::<i32>()
            .tagged((Repo::Dummy, World::Real))
            .from_value(2),
    ];
    let r = Injector::new().verify(&m, Roots::of::<i32>());
    // one defect, in both uncovered corners; the first is the counterexample
    assert_eq!(r.failures.len(), 1, "report:\n{r}");
    assert_eq!(r.failures[0].issue.kind, IssueKind::MissingBinding);
    assert_eq!(r.failures[0].regions, 2, "report:\n{r}");
    assert_eq!(names(&r.failures[0].under), ["repo:prod", "world:real"]);
    assert_eq!(
        names(&r.failures[0].counterexample),
        ["repo:prod", "world:real"]
    );
    // with one corner forbidden the other is the counterexample
    let r = Injector::new().verify_with(
        &m,
        Roots::of::<i32>(),
        &Verify::new().exclude((Repo::Prod, World::Real)),
    );
    assert_eq!(r.failures.len(), 1, "report:\n{r}");
    assert_eq!(r.failures[0].regions, 1, "report:\n{r}");
    assert_eq!(
        names(&r.failures[0].counterexample),
        ["repo:dummy", "world:mock"]
    );
}

#[test]
fn verify_unused_bindings() {
    let fallback = make::<i32>().from_value(0);
    let fork = module![
        make::<i32>().tagged(Repo::Prod).from_value(1),
        make::<i32>().tagged(Repo::Dummy).from_value(2),
    ];
    let injector = Injector::new();
    let root = || Roots::of::<i32>();

    // both choices of the axis have a binding of their own: the default is never selected
    let r = injector.verify(&module![fallback.clone(), fork.clone()], root());
    assert!(
        !r.ok() && r.failures.is_empty() && r.unused.len() == 1,
        "report:\n{r}"
    );
    assert!(r.unused[0].tags().is_empty(), "report:\n{r}");
    assert!(r.to_string().contains("i32"), "report:\n{r}");
    let allowed = injector.verify_with(
        &module![fallback.clone(), fork.clone()],
        root(),
        &Verify::new().allow_unused(),
    );
    assert!(
        allowed.ok() && allowed.unused.len() == 1,
        "with unused bindings allowed:\n{allowed}"
    );
    // The choices of an axis are those of its declaration. Beside a binding for prod alone the
    // default is what dummy gets; upstream, which infers the choices from the tags, calls it
    // shadowed.
    let beside_prod = module![
        fallback.clone(),
        make::<i32>().tagged(Repo::Prod).from_value(1)
    ];
    let r = injector.verify(&beside_prod, root());
    assert!(r.ok(), "a default beside one tagged binding:\n{r}");
    // with dummy forbidden the default is unused again
    let r = injector.verify_with(&beside_prod, root(), &Verify::new().exclude(Repo::Dummy));
    assert!(!r.ok() && r.unused.len() == 1, "with dummy excluded:\n{r}");
    // a binding whose condition is forbidden is not reported: it could not apply anyway
    let r = injector.verify_with(&fork, root(), &Verify::new().exclude(Repo::Prod));
    assert!(r.ok() && r.unused.is_empty(), "with prod excluded:\n{r}");
    // a binding whose condition never holds where its key is needed is reported
    let gated = module![
        make::<String>()
            .tagged(Repo::Prod)
            .from(|_: &i32| String::new()),
        make::<String>()
            .tagged(Repo::Dummy)
            .from_value("d".to_string()),
        fork.clone(),
        make::<i32>()
            .tagged((Repo::Dummy, World::Mock))
            .from_value(3),
    ];
    let r = injector.verify(&gated, Roots::of::<String>());
    assert!(
        !r.ok() && r.unused.len() == 2,
        "an i32 is needed under prod only:\n{r}"
    );
    assert_eq!(choice_names(r.unused[0].tags()), ["repo:dummy"]);
    assert_eq!(
        choice_names(r.unused[1].tags()),
        ["repo:dummy", "world:mock"]
    );
    // a binding that a failure names is not listed a second time
    let conflict = injector.verify(
        &module![make::<i32>().from_value(1), make::<i32>().from_value(2)],
        root(),
    );
    assert_eq!(conflict.failures.len(), 1, "report:\n{conflict}");
    assert_eq!(
        conflict.failures[0].issue.kind,
        IssueKind::ConflictingBindings
    );
    assert_eq!(conflict.failures[0].issue.bindings.len(), 2);
    assert!(conflict.unused.is_empty(), "report:\n{conflict}");
    // what the roots cannot need is not looked at
    let unreached = module![
        fork,
        make::<String>().from_value("a".to_string()),
        make::<String>().from_value("b".to_string()),
    ];
    let r = injector.verify(&unreached, root());
    assert!(r.ok(), "report:\n{r}");
}

/// The string named x, under the given choice, depending on the strings named `deps`.
fn x(tag: Repo, deps: &[&str]) -> drist::Bound<String> {
    let mut bound = make::<String>()
        .named("x")
        .tagged(tag)
        .from(never::<String>);
    for dependency in deps {
        bound = bound.add_dependency_named::<String>(*dependency);
    }
    bound
}

#[test]
fn verify_cycles() {
    // x needs y under prod only, y always needs x
    let real = module![
        x(Repo::Prod, &["y"]),
        x(Repo::Dummy, &[]),
        bind("y", &["x"])
    ];
    let r = Injector::new().verify(&real, s("y"));
    assert_eq!(r.failures.len(), 1, "report:\n{r}");
    let f = &r.failures[0];
    assert_eq!(f.issue.kind, IssueKind::DependencyCycle, "{f}");
    assert_eq!(f.issue.cycle.len(), 2, "{f}");
    assert_eq!(f.issue.bindings.len(), 2, "{f}");
    assert_eq!(names(&f.under), ["repo:prod"]);
    assert_eq!(names(&f.counterexample), ["repo:prod"]);
    assert_eq!(f.issue.key, s("y"), "{f}");
    assert_eq!(f.issue.cycle, [s("y"), s("x")], "{f}");
    let ok = Injector::new().verify_with(&real, s("y"), &Verify::new().exclude(Repo::Prod));
    assert!(ok.ok(), "with prod excluded:\n{ok}");
    // x needs y under prod, y needs x under dummy: the edges exist, but never together
    let apart = module![
        x(Repo::Prod, &["y"]),
        x(Repo::Dummy, &[]),
        make::<String>()
            .named("y")
            .tagged(Repo::Dummy)
            .from(never::<String>)
            .add_dependency_named::<String>("x"),
        make::<String>()
            .named("y")
            .tagged(Repo::Prod)
            .from(never::<String>),
    ];
    let ok = Injector::new().verify(&apart, Roots::keys_of([s("x"), s("y")]));
    assert!(ok.ok(), "a cycle that no activation selects:\n{ok}");
    // with x as the only root, y is needed under prod only: its binding for dummy never applies
    let r = Injector::new().verify(&apart, s("x"));
    assert!(r.failures.is_empty() && r.unused.len() == 1, "report:\n{r}");
    assert_eq!(choice_names(r.unused[0].tags()), ["repo:dummy"]);
}

#[test]
fn verify_names_each_cycle_in_its_own_failure() {
    let module = module![
        bind("a", &["b"]),
        bind("b", &["a"]),
        bind("c", &["c"]),
        bind("d", &["e"]),
        bind("e", &["d"]),
    ];
    let r = Injector::new().verify(&module, Roots::keys_of([s("a"), s("c"), s("e")]));
    let mut cycles: Vec<BTreeSet<String>> = r
        .failures
        .iter()
        .map(|f| {
            assert_eq!(f.issue.kind, IssueKind::DependencyCycle, "{f}");
            f.issue.cycle.iter().map(|key| key.to_string()).collect()
        })
        .collect();
    cycles.sort();
    let expected: Vec<BTreeSet<String>> =
        [vec![s("a"), s("b")], vec![s("c")], vec![s("d"), s("e")]]
            .iter()
            .map(|keys| keys.iter().map(|key| key.to_string()).collect())
            .collect();
    assert_eq!(cycles, expected, "report:\n{r}");
    // two cycles through one key
    let shared = module![bind("a", &["b", "c"]), bind("b", &["a"]), bind("c", &["a"])];
    let r = Injector::new().verify(&shared, s("a"));
    let mut cycles: Vec<Vec<String>> = r
        .failures
        .iter()
        .map(|f| {
            let mut keys: Vec<String> = f.issue.cycle.iter().map(|key| key.to_string()).collect();
            keys.sort();
            keys
        })
        .collect();
    cycles.sort();
    assert_eq!(
        cycles,
        [[s("a"), s("b")], [s("a"), s("c")]].map(|keys| keys.map(|key| key.to_string()).to_vec()),
        "report:\n{r}"
    );
}

#[derive(Clone, Copy)]
struct BadChoice(usize);
impl Axis for BadChoice {
    const NAME: &'static str = "bad";
    const CHOICES: &'static [&'static str] = &["prod", "dummy"];
    fn index(self) -> usize {
        self.0
    }
}

/// The axis "repo" once more, as another type with another choice.
#[derive(Clone, Copy)]
struct OtherRepo;
impl Axis for OtherRepo {
    const NAME: &'static str = "repo";
    const CHOICES: &'static [&'static str] = &["prod", "dummy", "staging"];
    fn index(self) -> usize {
        2
    }
}

#[test]
fn verify_refuses_faulty_input() {
    let good = module![
        make::<i32>().tagged(Repo::Prod).from_value(1),
        make::<i32>().tagged(Repo::Dummy).from_value(2),
    ];
    let root = || Roots::of::<i32>();
    let cases: Vec<(&str, Roots, Verify)> = vec![
        ("needs at least one root", Roots::default(), Verify::new()),
        (
            "an exclusion without choices",
            root(),
            Verify::new().exclude(()),
        ),
        (
            "a choice its axis does not have",
            root(),
            Verify::new().exclude(BadChoice(7)),
        ),
        (
            "two choices of an axis",
            root(),
            Verify::new().exclude((Repo::Prod, Repo::Dummy)),
        ),
        ("a budget of nothing", root(), Verify::new().budget(0)),
        (
            "another axis named repo",
            root(),
            Verify::new().exclude(OtherRepo),
        ),
        (
            "the second exclusion has two choices of an axis",
            root(),
            Verify::new()
                .exclude(World::Mock)
                .exclude((World::Mock, World::Real)),
        ),
    ];
    for (name, roots, options) in cases {
        let r = Injector::new().verify_with(&good, roots, &options);
        assert!(!r.ok(), "{name}: accepted");
        assert!(!r.invalid.is_empty(), "{name}: {r}");
        let invalid = r.invalid.clone();
        match r.into_result() {
            Err(Error::Definition(errors)) => assert_eq!(errors.0, invalid, "{name}"),
            other => panic!("{name}: definition errors expected: {other:?}"),
        }
    }
    // mistakes in definitions, wherever they are
    let faulty = module![
        good.clone(),
        make::<String>().from(String::new).annotate_arg(0, "x")
    ];
    let r = Injector::new().verify(&faulty, root());
    assert!(!r.ok(), "report: {r}");
    assert!(
        matches!(r.into_result(), Err(Error::Definition(_))),
        "a definition error expected"
    );
    // the same choice twice in an exclusion is one choice
    let r = Injector::new().verify_with(
        &good,
        root(),
        &Verify::new().exclude((Repo::Prod, Repo::Prod)),
    );
    assert!(r.ok(), "report: {r}");
}

#[test]
fn verify_budget() {
    const TIGHT: usize = 2;
    const AMPLE: usize = 1000;
    let app = verified_app();
    let exclusion = || Verify::new().exclude((Repo::Prod, Scene::Provided));
    let r = Injector::new().verify_with(&app, Roots::of::<Orders>(), &exclusion().budget(TIGHT));
    assert!(
        !r.ok() && r.incomplete && r.examined == TIGHT && r.unused.is_empty(),
        "report: {r}"
    );
    assert!(
        matches!(r.into_result(), Err(Error::Verification(_))),
        "an incomplete report is a verification error"
    );
    let enough =
        Injector::new().verify_with(&app, Roots::of::<Orders>(), &exclusion().budget(AMPLE));
    assert!(enough.ok() && enough.examined < AMPLE, "report: {enough}");
}

// ---- verification against planning ----

/// Verifies random modules and compares the report with planning under every complete
/// activation that the exclusions permit: the report passes exactly if no plan fails, every
/// counterexample fails planning in the way its failure says, and no binding reported as unused
/// is in any plan. Neither verification nor planning runs a constructor.
#[test]
fn verify_against_planning() {
    compare_with_planning(
        &GenOptions {
            sets: true,
            mutators: true,
            max_keys: 7,
            max_axes: 3,
            references: false,
        },
        77,
    );
}

/// The same with set elements that are references to other keys, weak and not, which the
/// generator of the Go port does not draw.
#[test]
fn verify_against_planning_with_references() {
    compare_with_planning(
        &GenOptions {
            sets: true,
            mutators: true,
            max_keys: 7,
            max_axes: 3,
            references: true,
        },
        78,
    );
}

fn compare_with_planning(options: &GenOptions, seed: u64) {
    const MODELS: usize = 1500;
    const MAX_EXCLUSIONS: usize = 3;
    let mut r = Rng::new(seed);
    let injector = Injector::new();
    let (mut failing, mut with_exclusions, mut counterexamples, mut unused) = (0, 0, 0, 0);
    for i in 0..MODELS {
        let model = models::generate(&mut r, &format!("m{i}"), options);
        let built = models::build(&model);
        let roots = Roots::keys_of(built.keys(&model.roots));
        let mut verify = Verify::new();
        let mut exclusions: Vec<Vec<Choice>> = Vec::new();
        if i % 2 == 1 {
            for _ in 0..r.below(MAX_EXCLUSIONS) {
                let mut conjunction = Vec::new();
                for (axis, choices) in &model.axes {
                    if r.chance(0.5) {
                        let value = &choices[r.below(choices.len())];
                        conjunction.push(
                            built.axes[axis]
                                .choice(value)
                                .expect("a choice of the model"),
                        );
                    }
                }
                if !conjunction.is_empty() {
                    verify = verify.exclude(conjunction.clone());
                    exclusions.push(conjunction);
                }
            }
        }
        if !exclusions.is_empty() {
            with_exclusions += 1;
        }
        let report = injector.verify_with(&built.module, &roots, &verify);
        assert!(
            report.invalid.is_empty() && !report.incomplete,
            "model {i}: {report}\n{}",
            model.protocol()
        );

        let permitted = |a: &Activation| {
            !exclusions
                .iter()
                .any(|conjunction| conjunction.iter().all(|c| a.choices().contains(c)))
        };
        let mut any_fails = false;
        // the ids of the bindings that some plan uses
        let mut in_plans: BTreeSet<String> = BTreeSet::new();
        for named in model.complete_activations() {
            let a = built.activation(&named);
            if !permitted(&a) {
                continue;
            }
            match injector.plan(&built.module, &a, &roots) {
                Ok(plan) => {
                    for step in plan.steps() {
                        let used = step
                            .binding()
                            .into_iter()
                            .chain(step.modifications())
                            .chain(step.elements());
                        for b in used {
                            if let Some(id) = built.id(b) {
                                in_plans.insert(id.to_string());
                            }
                        }
                    }
                }
                Err(Error::Planning(_)) => any_fails = true,
                Err(other) => panic!("model {i}: {other}"),
            }
        }
        assert_eq!(
            !report.failures.is_empty(),
            any_fails,
            "model {i}: {} failures reported, planning fails somewhere: {any_fails}\n{report}\n{}",
            report.failures.len(),
            model.protocol()
        );
        if any_fails {
            failing += 1;
        }
        for f in &report.failures {
            counterexamples += 1;
            assert!(
                f.counterexample.choices().len() == model.axes.len()
                    && permitted(&f.counterexample),
                "model {i}: the counterexample {} is not a complete permitted activation",
                f.counterexample
            );
            let issues = match injector.plan(&built.module, &f.counterexample, &roots) {
                Err(Error::Planning(error)) => error.issues,
                other => panic!(
                    "model {i}: planning under the counterexample {} of\n{f}\ngives {:?}\n{}",
                    f.counterexample,
                    other.map(|p| p.to_string()),
                    model.protocol()
                ),
            };
            let found = issues.iter().any(|issue| {
                issue.kind == f.issue.kind && issue.key == f.issue.key && issue.path == f.issue.path
            });
            assert!(
                found,
                "model {i}: under {} planning reports\n{issues:?}\nand not\n{f}\n{}",
                f.counterexample,
                model.protocol()
            );
        }
        for u in &report.unused {
            unused += 1;
            let id = built
                .id(u)
                .unwrap_or_else(|| panic!("model {i}: {u} is not a binding of the model"));
            assert!(
                !in_plans.contains(id),
                "model {i}: {id} is reported as unused and is part of a plan\n{report}\n{}",
                model.protocol()
            );
        }
        assert_eq!(
            built.calls.load(Ordering::SeqCst),
            0,
            "model {i}: verification or planning ran a constructor"
        );
    }
    println!(
        "{MODELS} modules: {failing} fail somewhere, {with_exclusions} with exclusions, {counterexamples} counterexamples replayed, {unused} unused bindings"
    );
    assert!(
        failing >= MODELS / 4 && counterexamples >= MODELS / 4 && unused >= MODELS / 10,
        "the test lost its subject: {failing} failing, {counterexamples} counterexamples, {unused} unused"
    );
}
