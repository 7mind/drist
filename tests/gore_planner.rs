//! Planning, after the planner tests of the Go port: the recorded answers of Scala distage
//! through the public interface, selection by activation, the order of steps, sets and
//! modifications in plans, imports, planning errors and the rendering of plans.

#[macro_use]
mod support;

use std::collections::BTreeSet;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use drist::{
    Activation, Axis, BindingKind, Choice, DIKey, Error, Functoid, Injector, IssueKind, Locator,
    Module, Roots, Set, StepKind, make, many, modify, module,
};
use support::gore::*;
use support::models::{self, BindKind, Built, Model, NamedActivation};
use support::{Repo, World};

// ---- the recorded answers of Scala distage, through the public interface ----

const CORPUS: &str = "distage-1.2.25.txt.gz";
const REFERENCES_CORPUS: &str = "distage-1.2.25-references.txt.gz";
const MIN_CASES: usize = 50_000;

fn corpus_text(name: &str) -> String {
    let path = format!("{}/tests/corpus/{name}", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(path).expect("the corpus is part of the repository");
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .expect("the corpus is gzipped text");
    text
}

/// A locator that has a component for every key of the model: upstream turns a reached key
/// without a binding into an import, which here needs surroundings that provide it.
fn everything(model: &Model, built: &Built) -> Locator {
    let mut names: BTreeSet<String> = model.sets.iter().cloned().collect();
    for b in &model.binds {
        names.insert(b.key.clone());
        names.extend(b.deps.iter().cloned());
        names.extend(b.reference.iter().map(|(target, _)| target.clone()));
    }
    names.extend(model.roots.iter().cloned());
    let mut module = Module::new();
    let mut roots = Roots::default();
    for name in &names {
        let key = built.key(name);
        module = if model.sets.contains(name) {
            module.with(
                make::<Set<String>>()
                    .named(name.as_str())
                    .from_value(Set::<String>::default()),
            )
        } else {
            module.with(
                make::<String>()
                    .named(name.as_str())
                    .from_value(format!("outside {name}")),
            )
        };
        roots = roots.and_key(key);
    }
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), roots)
        .expect("values need nothing");
    injector.produce(&plan).expect("values cannot fail")
}

/// A plan printed the way the oracle prints an upstream plan.
fn upstream_view(built: &Built, plan: &drist::Plan) -> String {
    let (mut calls, mut sets, mut imports) = (Vec::new(), Vec::new(), Vec::new());
    for step in plan.steps() {
        let name = step.key().name().expect("every key of a model is named");
        let id = |b: &drist::Binding| {
            built
                .oracle_name(b)
                .unwrap_or_else(|| panic!("{b} is not a binding of the model"))
                .to_string()
        };
        match step.kind() {
            StepKind::Import => imports.push(name.to_string()),
            StepKind::Set => {
                let mut ids: Vec<String> = step.elements().iter().map(id).collect();
                ids.sort();
                sets.push(format!("{name}=[{}]", ids.join("+")));
            }
            _ => {
                let mut ids: Vec<String> = step.binding().into_iter().map(id).collect();
                ids.extend(step.modifications().iter().map(id));
                ids.sort();
                calls.push(format!("{name}={}", ids.join("+")));
            }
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

/// Whether upstream refuses to plan because a set element or a modification anywhere in the
/// module is conditional on an axis without a choice. Upstream makes that check before it knows
/// what the roots reach; this port makes it for reached keys only.
fn upstream_module_wide_failure(model: &Model, activation: &NamedActivation) -> bool {
    model.binds.iter().any(|b| {
        let contradicted = b
            .tags
            .iter()
            .any(|(axis, value)| activation.get(axis).is_some_and(|chosen| chosen != value));
        let open = b
            .tags
            .iter()
            .any(|(axis, _)| !activation.contains_key(axis));
        b.kind != BindKind::Plain && !contradicted && open
    })
}

/// Replays the recorded answers of the Scala planner against `Injector::plan`. Every case must
/// give what upstream gives, or differ only by upstream's module-wide check of set elements and
/// modifications. No constructor may run.
#[test]
fn corpus_through_the_public_api() {
    replay(CORPUS);
}

/// The same for sets whose elements are references to other keys, weak and not; the Go port
/// replays these through its solver only.
#[test]
fn references_corpus_through_the_public_api() {
    replay(REFERENCES_CORPUS);
}

fn replay(name: &str) {
    let corpus = models::parse_corpus(&corpus_text(name));
    assert!(
        corpus.cases.len() >= MIN_CASES,
        "the corpus has only {} cases",
        corpus.cases.len()
    );
    let mut built: Vec<Option<(Built, Locator)>> = corpus.models.iter().map(|_| None).collect();
    let (mut agree, mut module_wide) = (0, 0);
    for case in &corpus.cases {
        let model = &corpus.models[case.model];
        let (b, parent) = built[case.model].get_or_insert_with(|| {
            let b = models::build(model);
            if let Err(errors) = b.module.validate() {
                panic!("model {}: {errors}", model.id);
            }
            let parent = everything(model, &b);
            (b, parent)
        });
        let injector = Injector::inherit(parent);
        let roots = Roots::keys_of(b.keys(&model.roots));
        let got = match injector.plan(&b.module, b.activation(&case.activation), roots) {
            Ok(plan) => upstream_view(b, &plan),
            Err(Error::Planning(_)) => "ERR".to_string(),
            Err(other) => panic!("model {}: {other}", model.id),
        };
        if got == case.upstream {
            agree += 1;
        } else if case.upstream == "ERR" && upstream_module_wide_failure(model, &case.activation) {
            module_wide += 1;
        } else {
            panic!(
                "model {} under {:?}\n upstream: {}\n here:     {got}\n{}",
                model.id,
                case.activation,
                case.upstream,
                model.protocol()
            );
        }
        assert_eq!(
            b.calls.load(Ordering::SeqCst),
            0,
            "planning ran a constructor"
        );
    }
    println!(
        "{name}: {} cases of {} models: {agree} agree with upstream, {module_wide} differ only by upstream's module-wide check",
        corpus.cases.len(),
        corpus.models.len()
    );
}

// ---- plans ----

#[test]
fn plan_selects_by_activation_and_prunes() {
    let m = module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(new_pg_repo),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(never::<PgRepo>),
        make::<Dsn>().from_value(Dsn("dsn".to_string())),
        make::<Logger>().from(never::<Logger>),
        make::<Service>().from(new_service),
        // never reached: neither its missing dependency nor its conflict matter
        make::<i32>().from(|_: &f64| 0),
        make::<i32>().from(|| 1),
    ];
    let prod = must_plan(&m, Repo::Prod, Roots::of::<Service>());
    let steps: Vec<(StepKind, DIKey)> = prod
        .steps()
        .iter()
        .map(|s| (s.kind(), s.key().clone()))
        .collect();
    assert_eq!(
        steps,
        [
            (StepKind::Make, DIKey::of::<Dsn>()),
            (StepKind::Make, DIKey::of::<dyn Repository>()),
            (StepKind::Make, DIKey::of::<Logger>()),
            (StepKind::Make, DIKey::of::<Service>()),
        ]
    );
    let repo = prod
        .step(&DIKey::of::<dyn Repository>())
        .expect("a step of the repository");
    let binding = repo.binding().expect("a step that makes has a binding");
    assert_eq!(binding.tags(), [Choice::of(Repo::Prod)]);
    assert_eq!(repo.dependencies(), [DIKey::of::<Dsn>()]);
    assert!(
        prod.step(&DIKey::of::<i32>()).is_none(),
        "an unreached key is in the plan"
    );
    let dummy = must_plan(&m, Repo::Dummy, Roots::of::<Service>());
    assert!(
        dummy.step(&DIKey::of::<Dsn>()).is_none() && dummy.steps().len() == 3,
        "the dependency of the other branch was not pruned:\n{dummy}"
    );
    assert_eq!(prod.activation(), &Activation::of(Repo::Prod));
    assert_eq!(prod.roots(), [DIKey::of::<Service>()]);
    assert!(prod.imports().is_empty());
    // no roots: nothing to do
    let empty = must_plan(&m, (), Roots::default());
    assert!(
        empty.steps().is_empty(),
        "a plan without roots has steps:\n{empty}"
    );
}

/// The examples of upstream's tests of axes; the rule itself is covered by the corpus.
#[test]
fn activation_rule_examples() {
    let val = |v: &str, tags: Vec<Choice>| {
        make::<String>()
            .named("k")
            .tagged(tags)
            .from_value(v.to_string())
    };
    #[derive(Debug, PartialEq)]
    enum Chosen {
        Value(String),
        Failure(IssueKind),
    }
    let chosen = |m: &Module, a: Activation| -> Chosen {
        let injector = Injector::new();
        match injector.plan(m, a, s("k")) {
            Ok(plan) => {
                let locator = injector.produce(&plan).expect("values cannot fail");
                let value = locator.get_named::<String>("k").expect("the root");
                Chosen::Value(value.to_string())
            }
            Err(Error::Planning(error)) => Chosen::Failure(error.issues[0].kind),
            Err(other) => panic!("unexpected error {other}"),
        }
    };
    let (prod, dummy) = (Choice::of(Repo::Prod), Choice::of(Repo::Dummy));
    let (real, mock) = (Choice::of(World::Real), Choice::of(World::Mock));
    let value = |v: &str| Chosen::Value(v.to_string());
    let failure = Chosen::Failure;

    // "choose between dependency implementations"
    let two = module![val("prod", vec![prod]), val("dummy", vec![dummy])];
    // "remove the sole existing implementation if the opposite axis is the current choice"
    let sole = module![val("prod", vec![prod])];
    // "should choose more specific binding" and the default beside a tagged one
    let default = module![val("default", vec![]), val("prod", vec![prod])];
    // "#1221: choose set elements with expected axis" in the form of plain bindings on two axes
    let both = module![
        val("prod", vec![prod]),
        val("prod+mock", vec![prod, mock]),
        val("dummy", vec![dummy])
    ];
    let cross = module![val("prod", vec![prod]), val("mock", vec![mock])];

    let cases: Vec<(&str, &Module, Vec<Choice>, Chosen)> = vec![
        ("two/prod", &two, vec![prod], value("prod")),
        ("two/dummy", &two, vec![dummy], value("dummy")),
        (
            "two/unset",
            &two,
            vec![],
            failure(IssueKind::ConflictingBindings),
        ),
        ("sole/prod", &sole, vec![prod], value("prod")),
        (
            "sole/unset: the only candidate is taken while its axis is open",
            &sole,
            vec![],
            value("prod"),
        ),
        (
            "sole/dummy",
            &sole,
            vec![dummy],
            failure(IssueKind::MissingBinding),
        ),
        (
            "default/prod: the tagged binding is more specific",
            &default,
            vec![prod],
            value("prod"),
        ),
        ("default/dummy", &default, vec![dummy], value("default")),
        (
            "default/unset: it is not known whether the tagged one applies",
            &default,
            vec![],
            failure(IssueKind::ConflictingBindings),
        ),
        (
            "both/prod+mock: the superset of tags wins",
            &both,
            vec![prod, mock],
            value("prod+mock"),
        ),
        ("both/prod+real", &both, vec![prod, real], value("prod")),
        (
            "both/prod: the axis of the more specific one is open",
            &both,
            vec![prod],
            failure(IssueKind::ConflictingBindings),
        ),
        (
            "cross/prod+mock: neither includes the other",
            &cross,
            vec![prod, mock],
            failure(IssueKind::ConflictingBindings),
        ),
        ("cross/prod+real", &cross, vec![prod, real], value("prod")),
        ("cross/dummy+mock", &cross, vec![dummy, mock], value("mock")),
        (
            "cross/dummy+real",
            &cross,
            vec![dummy, real],
            failure(IssueKind::MissingBinding),
        ),
    ];
    for (name, m, choices, want) in cases {
        assert_eq!(chosen(m, Activation::of(choices)), want, "{name}");
    }
    // an activation may choose on axes the module does not use
    assert_eq!(
        chosen(&two, Activation::of((Repo::Prod, Speed::Fast))),
        value("prod"),
        "an unrelated axis changed the choice"
    );
}

#[test]
fn steps_follow_dependencies_then_declaration_order() {
    // root needs e, d, c and a in that order; c needs b; e needs d
    let m = module![
        bind("a", &[]),
        bind("b", &[]),
        bind("c", &["b"]),
        bind("d", &[]),
        bind("e", &["d"]),
        bind("root", &["e", "d", "c", "a"]),
    ];
    assert_eq!(step_names(&must_plan(&m, (), s("root"))), "a b c d e root");
    // a dependency declared later comes as late as it may
    let late = module![
        bind("root", &["x", "y"]),
        bind("y", &["z"]),
        bind("x", &[]),
        bind("z", &[])
    ];
    assert_eq!(step_names(&must_plan(&late, (), s("root"))), "x z y root");
    // several roots, one plan; a root may depend on another
    assert_eq!(
        step_names(&must_plan(&m, (), [s("e"), s("c"), s("d")])),
        "b c d e"
    );
}

#[test]
fn sets_and_modifications_in_plans() {
    let prod = Choice::of(Repo::Prod);
    let m = module![
        many::<String>()
            .named("set")
            .add(Functoid::of(|_: &String| "a".to_string()).annotate_arg(0, "dep"))
            .add_value("b".to_string())
            .tagged(Repo::Prod)
            .add_value("c".to_string())
            .tagged(Repo::Dummy),
        bind("dep", &[]),
        bind("k", &[]),
        modify::<String>()
            .named("k")
            .by(|s: &String| format!("{s}1")),
        modify::<String>()
            .named("k")
            .tagged(Repo::Prod)
            .by(
                Functoid::of(|s: &String, extra: &String| format!("{s}{extra}"))
                    .annotate_arg(1, "extra")
            ),
        modify::<String>()
            .named("k")
            .tagged(Repo::Dummy)
            .by(|s: &String| format!("{s}3")),
        bind("extra", &[]),
        make::<i32>().from(
            Functoid::of(|_: &Set<String>, _: &String| 0)
                .annotate_arg(0, "set")
                .annotate_arg(1, "k")
        ),
        many::<String>().named("empty"),
    ];
    let set_key = DIKey::named::<Set<String>>("set");
    let empty_key = DIKey::named::<Set<String>>("empty");
    let p = must_plan(&m, prod, Roots::of::<i32>().and_key(empty_key.clone()));
    let set = p.step(&set_key).expect("the set is needed");
    assert_eq!(set.kind(), StepKind::Set);
    assert_eq!(set.elements().len(), 2, "{p}");
    assert_eq!(set.elements()[1].tags(), [prod]);
    assert_eq!(set.dependencies(), [s("dep")]);
    let k = p.step(&s("k")).expect("k is needed");
    assert_eq!(k.kind(), StepKind::Make);
    assert_eq!(k.modifications().len(), 2, "{p}");
    assert_eq!(k.modifications()[1].tags(), [prod]);
    // the component a modification receives is not a dependency of its step
    assert_eq!(k.dependencies(), [s("extra")]);
    let empty = p.step(&empty_key).expect("a root");
    assert_eq!(empty.kind(), StepKind::Set);
    assert!(empty.elements().is_empty());

    // an element or a modification on an axis without a choice: it is not known whether it takes
    // part
    let issues = plan_issues(&m, (), Roots::of::<i32>());
    assert_eq!(issues.len(), 4, "{issues:?}");
    for issue in &issues {
        assert_eq!(issue.kind, IssueKind::UnsetAxis, "{issue}");
        assert_eq!(issue.axis, Some("repo"), "{issue}");
        assert_eq!(issue.bindings.len(), 1, "{issue}");
        assert_eq!(issue.bindings[0].tags().len(), 1, "{issue}");
    }
    // but only where the roots reach
    must_plan(&m, (), s("dep"));
}

/// A locator with the given string values, named.
fn strings(values: &[&str]) -> Locator {
    let mut module = Module::new();
    let mut roots = Roots::default();
    for name in values {
        module = module.with(make::<String>().named(*name).from_value(name.to_string()));
        roots = roots.and_key(s(name));
    }
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), roots)
        .expect("values need nothing");
    injector.produce(&plan).expect("values cannot fail")
}

#[test]
fn imports() {
    let m = module![
        bind("root", &["outside", "inside"]),
        bind("inside", &["outside"])
    ];
    let issues = plan_issues(&m, (), s("root"));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::MissingBinding);
    assert_eq!(issues[0].key, s("outside"));
    let parent = strings(&["outside"]);
    let injector = Injector::inherit(&parent);
    let p = injector.plan(&m, (), s("root")).expect("the parent has it");
    assert_eq!(step_names(&p), "outside inside root");
    assert_eq!(p.imports(), [s("outside")]);
    assert_eq!(p.steps()[0].kind(), StepKind::Import);
    // a binding of the module takes precedence over what is provided
    let local = module![m, bind("outside", &[])];
    let p = injector.plan(&local, (), s("root")).expect("bound here");
    assert!(p.imports().is_empty(), "{p}");
}

// ---- failures ----

#[test]
fn planning_errors() {
    let at_needs = line!() + 1;
    let needs = make::<String>()
        .named("b")
        .from(Functoid::of(|_: &String| -> String { never() }).annotate_arg(0, "missing"));
    let m = module![
        bind("root", &["a", "b", "c", "d"]),
        make::<String>()
            .named("a")
            .tagged(Repo::Prod)
            .from_value("1".to_string()),
        make::<String>()
            .named("a")
            .tagged(Repo::Dummy)
            .from_value("2".to_string()),
        needs,
        modify::<String>().named("c").by(|s: &String| s.clone()),
        bind("d", &["e"]),
        bind("e", &["f"]),
        bind("f", &["d"]),
    ];
    let error = match Injector::new().plan(&m, World::Mock, s("root")) {
        Err(Error::Planning(error)) => error,
        other => panic!("a planning error expected: {other:?}"),
    };
    assert_eq!(error.activation, Activation::of(World::Mock));
    assert_eq!(error.roots, [s("root")]);
    assert_eq!(error.issues.len(), 4, "{error}");
    let by = |kind: IssueKind| {
        error
            .issues
            .iter()
            .find(|i| i.kind == kind)
            .unwrap_or_else(|| panic!("no {kind} in {error}"))
    };

    let conflict = by(IssueKind::ConflictingBindings);
    assert_eq!(conflict.key, s("a"));
    assert_eq!(conflict.path, [s("root"), s("a")]);
    assert_eq!(conflict.bindings.len(), 2);
    let missing = by(IssueKind::MissingBinding);
    assert_eq!(missing.key, s("missing"));
    assert_eq!(missing.path, [s("root"), s("b"), s("missing")]);
    assert_eq!(missing.bindings.len(), 1);
    assert_eq!(missing.bindings[0].origin().line(), at_needs);
    let orphan = by(IssueKind::ModificationWithoutBinding);
    assert_eq!(orphan.key, s("c"));
    assert_eq!(orphan.bindings.len(), 1);
    assert_eq!(orphan.bindings[0].kind(), BindingKind::Modify);
    let cycle = by(IssueKind::DependencyCycle);
    assert_eq!(cycle.cycle, [s("d"), s("e"), s("f")]);
    assert_eq!(cycle.bindings.len(), 3);
    assert_eq!(cycle.path, [s("root"), s("d")]);

    // the message is for people: it names the activation and every key at fault
    let text = Error::Planning(error.clone()).to_string();
    for fragment in [
        "world:mock",
        "String@a",
        "String@missing",
        "String@c",
        "String@d",
    ] {
        assert!(
            text.contains(fragment),
            "the message lacks {fragment:?}:\n{text}"
        );
    }
    // a component that depends on itself is a cycle of one
    let own = plan_issues(&module![bind("s", &["s"])], (), s("s"));
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(own[0].kind, IssueKind::DependencyCycle);
    assert_eq!(own[0].cycle, [s("s")]);
    // a cycle that the activation does not select is no cycle
    let gated = module![
        make::<String>()
            .named("x")
            .tagged(Repo::Prod)
            .from(Functoid::of(|_: &String| String::new()).annotate_arg(0, "y")),
        make::<String>()
            .named("x")
            .tagged(Repo::Dummy)
            .from_value("x".to_string()),
        make::<String>()
            .named("y")
            .from(Functoid::of(|_: &String| String::new()).annotate_arg(0, "x")),
    ];
    must_plan(&gated, Repo::Dummy, s("y"));
    let issues = plan_issues(&gated, Repo::Prod, s("y"));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::DependencyCycle);
}

#[derive(Clone, Copy)]
struct BadRepo(usize);
impl Axis for BadRepo {
    const NAME: &'static str = "badrepo";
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
fn plan_refuses_faulty_input() {
    let good = module![bind("k", &[])];
    // a mistake in a definition is reported even where no root reaches it
    let faulty = module![
        good.clone(),
        make::<i32>().from(|| 1).annotate_arg(0, "x"),
        many::<f64>().tagged(Repo::Prod),
    ];
    match Injector::new().plan(&faulty, (), s("k")) {
        Err(Error::Definition(errors)) => assert_eq!(errors.0.len(), 2, "{errors}"),
        other => panic!("definition errors expected: {other:?}"),
    }
    // a choice that its axis does not have, in the activation
    match Injector::new().plan(&good, BadRepo(7), s("k")) {
        Err(Error::Definition(errors)) => assert_eq!(errors.0.len(), 1, "{errors}"),
        other => panic!("a definition error expected: {other:?}"),
    }
    // an activation with an axis that is another type of the name of an axis of the module
    let tagged = module![
        make::<String>()
            .named("k")
            .tagged(Repo::Prod)
            .from_value("v".to_string())
    ];
    match Injector::new().plan(&tagged, OtherRepo, s("k")) {
        Err(Error::Definition(errors)) => assert_eq!(errors.0.len(), 1, "{errors}"),
        other => panic!("a definition error expected: {other:?}"),
    }
}

// ---- rendering and reuse ----

#[test]
fn plan_rendering() {
    let m = module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(new_pg_repo),
        make::<Service>().from(new_service),
        modify::<Service>().by(|s: Arc<Service>| s),
        many::<dyn Plugin>().add(new_audit_plugin),
        make::<i32>().from(|_: &Service, _: &Set<dyn Plugin>| 0),
    ];
    let parent_module = module![
        make::<Dsn>().from_value(Dsn("x".to_string())),
        make::<Logger>().from_value(Logger {
            prefix: String::new()
        }),
    ];
    let injector = Injector::new();
    let parent_plan = injector
        .plan(&parent_module, (), Roots::of::<Dsn>().and::<Logger>())
        .expect("values need nothing");
    let parent = injector.produce(&parent_plan).expect("values cannot fail");
    let p = Injector::inherit(&parent)
        .plan(&m, Repo::Prod, Roots::of::<i32>())
        .expect("the parent provides the rest");
    let kinds: Vec<StepKind> = p.steps().iter().map(|s| s.kind()).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Import,
            StepKind::Import,
            StepKind::Make,
            StepKind::Make,
            StepKind::Set,
            StepKind::Make
        ]
    );
    // the rendering is for people: it names every key, every function and the condition
    let text = p.to_string();
    for fragment in [
        "repo:prod",
        "Dsn",
        "Logger",
        "dyn Repository",
        "new_pg_repo",
        "Service",
        "new_service",
        "Set<dyn Plugin>",
        "new_audit_plugin",
        "i32",
        "gore_planner.rs",
    ] {
        assert!(
            text.contains(fragment),
            "the rendering lacks {fragment:?}:\n{text}"
        );
    }
    let dot = p.to_dot();
    assert!(dot.starts_with("digraph plan {"), "{dot}");
    let nodes = dot.lines().filter(|l| l.contains("[label=")).count();
    assert_eq!(nodes, p.steps().len(), "{dot}");
    // DSN and Logger are imported; Repository, Service and the set need one each, i32 two
    assert_eq!(dot.matches(" -> ").count(), 6, "{dot}");
    let imported = dot
        .lines()
        .filter(|l| l.contains("(imported)") && l.contains("dashed"))
        .count();
    assert_eq!(imported, 2, "{dot}");
    let root = dot
        .lines()
        .filter(|l| l.contains("bold"))
        .collect::<Vec<_>>();
    assert_eq!(root.len(), 1, "{dot}");
    assert!(root[0].contains("i32"), "{dot}");
}

#[test]
fn plans_are_deterministic() {
    let m = module![
        bind("root", &["a", "b"]),
        bind("a", &["c"]),
        bind("b", &["c"]),
        bind("c", &[]),
        many::<String>().named("s").add_value("x".to_string()),
        modify::<String>().named("a").by(|s: &String| s.clone()),
    ];
    let before = m.to_string();
    let roots = Roots::keys_of([s("root"), DIKey::named::<Set<String>>("s")]);
    let first = must_plan(&m, (), &roots);
    let text = first.to_string();
    for run in 0..20 {
        let again = must_plan(&m, (), &roots);
        assert_eq!(again.to_string(), text, "run {run} gave another plan");
    }
    assert_eq!(m.to_string(), before);
}

/// The roots are a set.
#[test]
fn roots_are_a_set() {
    let m = module![bind("a", &["b"]), bind("b", &[]), bind("c", &[])];
    let plan = must_plan(
        &m,
        (),
        Roots::keys_of([s("c"), s("a"), s("c"), s("a"), s("b")]),
    );
    assert_eq!(plan.roots(), [s("c"), s("a"), s("b")]);
    assert_eq!(plan.steps().len(), 3);
    // and in what a failure reports
    match Injector::new().plan(&m, (), Roots::keys_of([s("x"), s("x")])) {
        Err(Error::Planning(error)) => {
            assert_eq!(error.roots.len(), 1);
            assert_eq!(error.issues.len(), 1);
        }
        other => panic!("a planning error expected: {other:?}"),
    }
    // the roots of `Roots` itself are a set
    assert_eq!(
        Roots::of::<i32>()
            .and::<i32>()
            .and_named::<i32>("x")
            .keys()
            .len(),
        2
    );
}
