//! The definitions of modules, after the module tests of the Go port: axes, single bindings,
//! sets, modifications, aliases, origins, annotations, composition and overrides.

#[macro_use]
mod support;

use std::collections::BTreeSet;
use std::sync::Arc;

use drist::{
    Access, Activation, Axis, AxisInfo, Binding, BindingKind, Choice, DIKey, Functoid, Injector,
    Lifecycle, Module, Roots, Set, Subcontext, make, make_subcontext, many, modify, module,
};
use support::gore::*;
use support::models::Rng;
use support::{Journal, Repo, World};

fn only(module: &Module) -> Binding {
    assert_eq!(
        module.bindings().len(),
        1,
        "one binding expected:\n{module}"
    );
    module.bindings()[0].clone()
}

/// Validates a module that must have exactly `count` mistakes, and returns them.
fn want_errors(what: &str, module: Module, count: usize) -> Vec<drist::DefinitionError> {
    match module.validate() {
        Ok(()) => panic!("{what}: accepted"),
        Err(errors) => {
            assert_eq!(errors.0.len(), count, "{what}: {errors}");
            errors.0
        }
    }
}

fn want_valid(what: &str, module: Module) {
    if let Err(errors) = module.validate() {
        panic!("{what}: {errors}");
    }
}

fn tags_of(binding: &Binding) -> Vec<String> {
    choice_names(binding.tags())
}

/// A hand-written axis whose declaration or choice is faulty in one way.
macro_rules! faulty_axis {
    ($name:ident, $axis:literal, [$($choice:literal),*]) => {
        #[derive(Clone, Copy)]
        struct $name(usize);
        impl Axis for $name {
            const NAME: &'static str = $axis;
            const CHOICES: &'static [&'static str] = &[$($choice),*];
            fn index(self) -> usize {
                self.0
            }
        }
    };
}

faulty_axis!(Dup, "dup", ["a", "a"]);
faulty_axis!(Nameless, "", ["a"]);
faulty_axis!(NoChoices, "empty", []);
faulty_axis!(BlankChoice, "blank", ["a", ""]);
faulty_axis!(ColonName, "a:b", ["x"]);
// the axis "repo" once more: with the same choices in another order, and with another choice
faulty_axis!(SameRepo, "repo", ["dummy", "prod"]);
faulty_axis!(OtherRepo, "repo", ["prod", "dummy", "staging"]);

fn value_of<T: Send + Sync + 'static>(
    module: &Module,
    activation: impl Into<Activation>,
    key: DIKey,
) -> Arc<T> {
    let injector = Injector::new();
    let plan = injector
        .plan(module, activation, Roots::from(key.clone()))
        .unwrap_or_else(|e| panic!("planning failed: {e}"));
    let locator = injector
        .produce(&plan)
        .unwrap_or_else(|e| panic!("provisioning failed: {e}"));
    let value = match key.name() {
        Some(name) => locator.get_named::<T>(name.to_string()),
        None => locator.get::<T>(),
    };
    value.unwrap_or_else(|e| panic!("lookup failed: {e}"))
}

// ---- axes ----

#[test]
fn axes() {
    assert_eq!(Speed::NAME, "mode");
    assert_eq!(Speed::CHOICES, ["fast", "slow"]);
    let c = Choice::of(Speed::Slow);
    assert_eq!(c.axis(), AxisInfo::of::<Speed>());
    assert_eq!(c.axis().name(), "mode");
    assert_eq!(c.name(), "slow");
    assert_eq!(c.to_string(), "mode:slow");

    want_valid(
        "tagged",
        module![
            make::<i32>()
                .tagged((Repo::Prod, Speed::Fast))
                .from_value(1)
        ],
    );
    // the same choice twice is the same condition
    let twice = only(&module![
        make::<i32>()
            .tagged(Repo::Prod)
            .tagged(Repo::Prod)
            .from_value(1)
    ]);
    assert!(twice.defects().is_empty(), "{twice}");
    assert_eq!(tags_of(&twice), ["repo:prod"]);
    // a position that the axis does not have: only an axis written by hand can give one
    faulty_axis!(Bad, "bad", ["prod", "dummy"]);
    want_errors(
        "unknown choice",
        module![make::<i32>().tagged(Bad(7)).from_value(1)],
        1,
    );
    want_errors(
        "two choices of an axis",
        module![
            make::<i32>()
                .tagged((Repo::Prod, Repo::Dummy))
                .from_value(1)
        ],
        1,
    );
}

#[test]
fn faulty_axis_declarations_are_reported_once_per_axis() {
    let m = module![
        make::<i32>().named("1").tagged(Dup(0)).from_value(1),
        make::<i32>().named("2").tagged(Dup(0)).from_value(2),
    ];
    let errors = want_errors("a choice listed twice", m, 1);
    // the mistake belongs to the axis, not to a binding; an axis has no position of its own
    assert_eq!(errors[0].key, None, "{}", errors[0]);
    for (what, module) in [
        (
            "an axis needs a name",
            module![make::<i32>().tagged(Nameless(0)).from_value(1)],
        ),
        (
            "has no choices",
            module![make::<i32>().tagged(NoChoices(0)).from_value(1)],
        ),
        (
            "has an empty choice",
            module![make::<i32>().tagged(BlankChoice(0)).from_value(1)],
        ),
        (
            "must not contain a colon",
            module![make::<i32>().tagged(ColonName(0)).from_value(1)],
        ),
    ] {
        assert!(module.validate().is_err(), "{what}: accepted");
    }
}

#[test]
fn axes_are_identified_by_type() {
    // An axis is a type: two types with the name "repo" are two axes with one name, a mistake
    // whatever their choices, where the Go port compares the lists of choices.
    let same = module![
        make::<i32>().named("a").tagged(Repo::Prod).from_value(1),
        make::<i32>().named("b").tagged(SameRepo(0)).from_value(2),
    ];
    let errors = want_errors("one name, two types", same, 1);
    assert_eq!(errors[0].key, None);
    let other = module![
        make::<i32>().named("a").tagged(Repo::Prod).from_value(1),
        make::<i32>().named("b").tagged(OtherRepo(2)).from_value(2),
    ];
    want_errors("one name, other choices", other, 1);
    want_valid(
        "one type twice",
        module![
            make::<i32>().named("a").tagged(Repo::Prod).from_value(1),
            make::<i32>().named("b").tagged(Repo::Dummy).from_value(2),
        ],
    );
}

#[test]
fn activation() {
    let a = Activation::of((Repo::Prod, World::Mock));
    let b = a.clone().with((Repo::Dummy, Speed::Fast));
    assert_eq!(a.to_string(), "repo:prod, world:mock");
    assert_eq!(b.to_string(), "mode:fast, repo:dummy, world:mock");
    assert_eq!(Activation::empty().to_string(), "(empty)");
    // by the name of the axis, although '-' comes before ':'
    axis_by_hand!(Api, "api", [V1 = "v1"]);
    axis_by_hand!(ApiVersion, "api-version", [V2 = "v2"]);
    assert_eq!(
        Activation::of((ApiVersion::V2, Api::V1)).to_string(),
        "api:v1, api-version:v2"
    );
    assert_eq!(a.choices().len(), 2);
    // deriving b left a as it was
    assert_eq!(
        a.choice_of(&AxisInfo::of::<Repo>()),
        Some(Choice::of(Repo::Prod))
    );
}

// ---- single bindings ----

#[test]
fn make_binds_a_key() {
    let b = only(&module![make::<dyn Repository>().from(new_pg_repo)]);
    assert_eq!(b.key(), &DIKey::of::<dyn Repository>());
    assert_eq!(b.kind(), BindingKind::Make);
    assert!(b.defects().is_empty());
    assert_eq!(b.dependencies(), [DIKey::of::<Dsn>()]);
    // the order of named, tagged and the implementation does not matter
    let x = only(&module![
        make::<dyn Repository>()
            .named("main")
            .tagged(Repo::Prod)
            .from(new_pg_repo)
    ]);
    let y = only(&module![
        make::<dyn Repository>()
            .from(new_pg_repo)
            .tagged(Repo::Prod)
            .named("main")
    ]);
    for b in [&x, &y] {
        assert_eq!(b.key(), &DIKey::named::<dyn Repository>("main"));
        assert_eq!(tags_of(b), ["repo:prod"]);
        assert!(b.defects().is_empty());
    }
    assert_eq!(x, y, "the same definition, written in another order");

    let v = module![make::<dyn Repository>().from_value(PgRepo {
        dsn: "v".to_string()
    })];
    assert!(only(&v).dependencies().is_empty());
    let injector = Injector::new();
    let got = injector
        .run(&v, (), |r: &dyn Repository| r.get(1))
        .expect("a value needs nothing");
    assert_eq!(got, "v/1");

    let u = only(&module![
        make::<dyn Repository>().using_named::<PgRepo, _>("pg")
    ]);
    assert_eq!(u.dependencies(), [DIKey::named::<PgRepo>("pg")]);
    let f = only(&module![make::<Service>().from(Functoid::of(new_service))]);
    assert!(f.defects().is_empty());
    assert_eq!(f.dependencies().len(), 2);

    // the first mistake is the one reported; later steps do not hide it
    want_errors(
        "annotation after a faulty annotation",
        module![
            make::<Service>()
                .from(new_service)
                .annotate_arg(5, "x")
                .annotate_arg(0, "main")
        ],
        1,
    );
}

#[test]
fn resource_bindings() {
    let journal = Journal::new();
    let (opened, closed) = (journal.clone(), journal.clone());
    let lifecycle = journal.clone();
    let shapes: Vec<(&str, Module)> = vec![
        (
            "acquire and release",
            module![make::<dyn Repository>().from_resource(
                move |dsn: &Dsn| {
                    opened.write("open");
                    PgRepo { dsn: dsn.0.clone() }
                },
                move |_: &PgRepo| closed.write("close"),
            )],
        ),
        (
            "a constructor that returns a lifecycle",
            module![make::<dyn Repository>().from(move |dsn: &Dsn| {
                lifecycle.write("open");
                let release = lifecycle.clone();
                Lifecycle::new(PgRepo { dsn: dsn.0.clone() }, move || {
                    release.write("close")
                })
            })],
        ),
    ];
    for (name, definitions) in shapes {
        let b = only(&definitions);
        assert!(b.defects().is_empty(), "{name}: {b}");
        assert!(!b.is_async(), "{name}");
        assert_eq!(b.dependencies(), [DIKey::of::<Dsn>()], "{name}");
        let app = module![definitions, make::<Dsn>().from_value(Dsn("x".to_string()))];
        let got = Injector::new()
            .run(&app, (), |r: &dyn Repository| r.get(2))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(got, "x/2", "{name}");
        assert_eq!(journal.take(), ["open", "close"], "{name}");
    }
}

#[test]
fn bound_bindings_adjust_their_provider() {
    struct Replication;
    let ctor = |_: Arc<PgRepo>, _: Arc<PgRepo>| Replication;
    let b = only(&module![
        make::<Replication>()
            .from(ctor)
            .annotate_arg(0, "primary")
            .annotate_arg(1, "replica")
            .add_dependency::<Logger>()
    ]);
    assert!(b.defects().is_empty(), "{b}");
    assert_eq!(
        b.dependencies(),
        [
            DIKey::named::<PgRepo>("primary"),
            DIKey::named::<PgRepo>("replica"),
            DIKey::of::<Logger>()
        ]
    );
    assert_eq!(b.params()[2].access(), Access::OrderOnly);
    want_errors(
        "position out of range",
        module![make::<Replication>().from(ctor).annotate_arg(5, "x")],
        1,
    );
}

#[test]
fn aliases() {
    let at_make = line!() + 1;
    let d = make::<PgRepo>()
        .from_value(PgRepo { dsn: String::new() })
        .aliased::<dyn Repository, _>()
        // after the alias: it is conditional all the same
        .tagged(Repo::Prod)
        .aliased_named::<dyn Repository, _>("second");
    let m = module![d.clone()];
    let bs = m.bindings();
    assert_eq!(bs.len(), 3, "a binding and two aliases expected:\n{m}");
    assert_eq!(bs[0].key(), &DIKey::of::<PgRepo>());
    assert_eq!(bs[0].origin().line(), at_make);
    let alias_lines = [at_make + 2, at_make + 5];
    for (i, key) in [
        DIKey::of::<dyn Repository>(),
        DIKey::named::<dyn Repository>("second"),
    ]
    .into_iter()
    .enumerate()
    {
        let a = &bs[i + 1];
        assert_eq!(a.key(), &key, "alias {i}");
        assert_eq!(a.kind(), BindingKind::Make, "alias {i}");
        assert!(a.defects().is_empty(), "alias {i}");
        assert_eq!(tags_of(a), ["repo:prod"], "alias {i}");
        assert_eq!(a.dependencies(), [DIKey::of::<PgRepo>()], "alias {i}");
        assert_eq!(a.origin().line(), alias_lines[i], "alias {i}");
    }
    // renaming the binding redirects its aliases
    let renamed = module![d.named("pg")];
    assert_eq!(
        renamed.bindings()[1].dependencies(),
        [DIKey::named::<PgRepo>("pg")]
    );
    want_errors(
        "alias equal to the key",
        module![
            make::<PgRepo>()
                .from_value(PgRepo { dsn: String::new() })
                .aliased::<PgRepo, _>()
        ],
        1,
    );
}

// ---- sets ----

#[test]
fn sets() {
    let at_declaration = line!() + 1;
    let s = many::<dyn Plugin>()
        .add(new_audit_plugin)
        .tagged(Repo::Prod)
        .add_value(NamedPlugin("metrics"))
        .add_ref_named::<NamedPlugin, _>("extra")
        .tagged(World::Mock)
        .tagged(Speed::Fast);
    let m = module![s.clone()];
    let bs = m.bindings();
    assert_eq!(
        bs.len(),
        4,
        "a declaration and three elements expected:\n{m}"
    );
    let key = DIKey::of::<Set<dyn Plugin>>();
    assert_eq!(bs[0].kind(), BindingKind::Set);
    assert_eq!(bs[0].key(), &key);
    assert_eq!(bs[0].implementation(), None);
    assert!(bs[0].params().is_empty());
    assert_eq!(bs[0].origin().line(), at_declaration);
    assert!(bs[0].tags().is_empty());
    let want_tags: [&[&str]; 3] = [&["repo:prod"], &[], &["mode:fast", "world:mock"]];
    let want_deps = [
        vec![DIKey::of::<Logger>()],
        vec![],
        vec![DIKey::named::<NamedPlugin>("extra")],
    ];
    let want_lines = [at_declaration + 1, at_declaration + 3, at_declaration + 4];
    for (i, e) in bs[1..].iter().enumerate() {
        assert_eq!(e.kind(), BindingKind::Element, "element {i}");
        assert_eq!(e.key(), &key, "element {i}");
        assert!(e.defects().is_empty(), "element {i}");
        assert_eq!(tags_of(e), want_tags[i], "element {i}");
        assert_eq!(e.dependencies(), want_deps[i], "element {i}");
        assert_eq!(e.origin().line(), want_lines[i], "element {i}");
    }
    // a name applies to the set and to every element
    for b in module![s.named("main")].bindings() {
        assert_eq!(b.key(), &DIKey::named::<Set<dyn Plugin>>("main"), "{b}");
    }
    let empty = only(&module![many::<dyn Plugin>()]);
    assert_eq!(empty.kind(), BindingKind::Set);
    assert!(empty.defects().is_empty());
    want_errors(
        "tagged before add",
        module![many::<dyn Plugin>().tagged(Repo::Prod)],
        1,
    );
    want_errors(
        "a faulty condition on an element",
        module![
            many::<dyn Plugin>()
                .add_value(NamedPlugin("x"))
                .tagged((Repo::Prod, Repo::Dummy))
        ],
        1,
    );
}

// ---- modifications ----

fn by(logger: &Logger, dsn: &Dsn) -> Logger {
    Logger {
        prefix: format!("{}{}", logger.prefix, dsn.0),
    }
}

#[test]
fn modifications() {
    let cases: Vec<(&str, drist::Modification<Logger>)> = vec![
        ("named first", modify::<Logger>().named("main").by(by)),
        ("named last", modify::<Logger>().by(by).named("main")),
        (
            "a functoid",
            modify::<Logger>().by(Functoid::of(by)).named("main"),
        ),
    ];
    for (name, d) in cases {
        let m = module![d.tagged(Repo::Prod)];
        let b = only(&m);
        let key = DIKey::named::<Logger>("main");
        assert_eq!(b.kind(), BindingKind::Modify, "{name}");
        assert_eq!(b.key(), &key, "{name}");
        assert!(b.defects().is_empty(), "{name}: {b}");
        assert_eq!(tags_of(&b), ["repo:prod"], "{name}");
        // the first parameter is the component under its key; the rest are dependencies
        assert_eq!(b.dependencies(), [key, DIKey::of::<Dsn>()], "{name}");
        let app = module![
            m,
            make::<Logger>().named("main").from_value(Logger {
                prefix: "a".to_string()
            }),
            make::<Dsn>().from_value(Dsn("b".to_string())),
        ];
        let got = value_of::<Logger>(&app, Repo::Prod, DIKey::named::<Logger>("main"));
        assert_eq!(got.prefix, "ab", "{name}");
    }
    // a fallible function is fine
    want_valid(
        "a fallible modification",
        module![
            modify::<PgRepo>()
                .by(|r: &PgRepo| -> Result<PgRepo, EmptyDsn> { Ok(PgRepo { dsn: r.dsn.clone() }) })
        ],
    );
    // a functoid is not checked by the compiler: what it receives first is checked here
    want_errors(
        "no parameter",
        module![modify::<Logger>().by(Functoid::of(|| Logger {
            prefix: String::new()
        }))],
        1,
    );
    want_errors(
        "first parameter of another type",
        module![
            modify::<Logger>().by(Functoid::of(|d: &Dsn, l: &Logger| Logger {
                prefix: format!("{}{}", l.prefix, d.0)
            }))
        ],
        1,
    );
    want_errors(
        "first parameter is an added dependency",
        module![
            modify::<Logger>().by(Functoid::of(|| Logger {
                prefix: String::new()
            })
            .add_dependency::<Logger>())
        ],
        1,
    );
}

// ---- origins ----

#[test]
fn origins_point_at_the_definition() {
    let line = line!();
    let m = module![
        make::<i32>().from_value(1),
        make::<i32>()
            .named("chain")
            .tagged(Repo::Prod)
            .from_value(2),
        modify::<i32>().by(|i: &i32| *i),
    ];
    let want = [line + 2, line + 3, line + 7];
    for (i, b) in m.bindings().iter().enumerate() {
        assert_eq!(b.origin().line(), want[i], "binding {i}: {}", b.origin());
        assert!(
            b.origin().file().ends_with("gore_module.rs"),
            "{}",
            b.origin()
        );
    }
    let rendered = m.bindings()[0].origin().to_string();
    assert!(
        rendered.ends_with(&format!("gore_module.rs:{}", line + 2)),
        "{rendered}"
    );
}

// ---- value semantics of the DSL ----

/// Six axes named ax0 to ax5 with the choices on and off.
#[derive(Clone, Copy)]
struct Toggle<const N: usize>(bool);

const TOGGLE_NAMES: [&str; 6] = ["ax0", "ax1", "ax2", "ax3", "ax4", "ax5"];

impl<const N: usize> Axis for Toggle<N> {
    const NAME: &'static str = TOGGLE_NAMES[N];
    const CHOICES: &'static [&'static str] = &["on", "off"];
    fn index(self) -> usize {
        if self.0 { 0 } else { 1 }
    }
}

fn toggles() -> [Choice; 3] {
    [
        Choice::of(Toggle::<0>(true)),
        Choice::of(Toggle::<1>(true)),
        Choice::of(Toggle::<2>(true)),
    ]
}

#[test]
fn definitions_are_values() {
    let mut set = many::<i32>().add_value(0);
    let mut modification = modify::<i32>().by(|i: &i32| *i);
    let mut bound = make::<i32>().from_value(1);
    let mut grown = many::<i32>();
    for (i, c) in toggles().into_iter().enumerate() {
        set = set.tagged(c);
        modification = modification.tagged(c);
        bound = bound.tagged(c).aliased_named::<i32, _>(i.to_string());
        grown = grown.add_value(i as i32);
    }
    let all = |set: &drist::Many<i32>,
               modification: &drist::Modification<i32>,
               bound: &drist::Bound<i32>,
               grown: &drist::Many<i32>| {
        module![
            set.clone(),
            modification.clone(),
            bound.clone(),
            grown.clone()
        ]
    };
    let before = all(&set, &modification, &bound, &grown);
    let before_text = before.to_string();

    let (on, off) = (
        Choice::of(Toggle::<3>(true)),
        Choice::of(Toggle::<4>(false)),
    );
    let x = (
        set.clone().tagged(on),
        modification.clone().tagged(on),
        bound.clone().tagged(on),
    );
    let x_alias = bound.clone().aliased_named::<i32, _>("x");
    let x_grown = grown.clone().add(|| 100);
    let x_module = || {
        module![
            x.0.clone(),
            x.1.clone(),
            x.2.clone(),
            x_alias.clone(),
            x_grown.clone()
        ]
    };
    let x_before = x_module();
    // the siblings: derived from the same values, after x
    let _siblings = (
        set.clone().tagged(off),
        modification.clone().tagged(off),
        bound.clone().tagged(off),
        bound.clone().aliased_named::<i32, _>("y"),
        grown.clone().add(|| 200),
    );

    let after = all(&set, &modification, &bound, &grown);
    assert_eq!(
        after, before,
        "a derived definition changed the one it was derived from"
    );
    assert_eq!(after.to_string(), before_text);
    assert_eq!(x_module(), x_before, "a definition changed its sibling");

    // what is derived from x now sees what x was given, not what its siblings were given
    let later = module![
        x.0.named("later"),
        x.1.named("later"),
        x.2.named("later"),
        x_alias.named("later"),
        x_grown.named("later"),
    ];
    let with_on = later
        .bindings()
        .iter()
        .filter(|b| b.tags().contains(&on))
        .count();
    // the element of the set, the modification, the binding and its three aliases
    assert_eq!(with_on, 6, "conditions leaked between siblings:\n{later}");
    assert!(
        later.bindings().iter().all(|b| !b.tags().contains(&off)),
        "conditions leaked between siblings:\n{later}"
    );
    let keys: BTreeSet<String> = later.keys().iter().map(ToString::to_string).collect();
    assert!(keys.contains("i32@x"), "{later}");
    assert!(
        !keys.contains("i32@y"),
        "aliases leaked between siblings:\n{later}"
    );
    let grown_elements = later
        .bindings()
        .iter()
        .filter(|b| {
            b.key() == &DIKey::named::<Set<i32>>("later") && b.kind() == BindingKind::Element
        })
        .count();
    // the element of the first set, three values of the grown one and its added element
    assert_eq!(
        grown_elements, 5,
        "set elements leaked between siblings:\n{later}"
    );

    // every value of the DSL is a definition of its own, and stays the same definition
    let a = make::<i32>().from_value(1);
    let b = a.clone().named("b");
    assert_eq!(module![a.clone(), a, b.clone(), b].bindings().len(), 2);
    // growing a set keeps its declaration and the elements it had
    let s1 = many::<i32>().add_value(1);
    let (s2, s3) = (s1.clone().add_value(2), s1.clone().add_value(3));
    let grown = module![s1, s2.clone(), s3];
    assert_eq!(grown.bindings().len(), 4, "{grown}");
    // tagging the last element makes it another element, the earlier ones stay
    let s4 = s2.clone().tagged(Repo::Prod);
    let tagged = module![s2, s4];
    assert_eq!(tagged.bindings().len(), 4, "{tagged}");
}

// ---- modules ----

#[test]
fn module_of() {
    let a = make::<i32>().named("a").from_value(1);
    let b = make::<i32>().named("b").from_value(2);
    let c = make::<i32>().named("c").from_value(3);
    let base = module![a.clone()];
    let (left, right) = (module![base.clone(), b], module![c, base]);
    let diamond = module![left, right, a];
    let names: Vec<&str> = diamond
        .bindings()
        .iter()
        .map(|x| x.key().name().unwrap_or("-"))
        .collect();
    // each definition once, at its first position
    assert_eq!(names, ["a", "b", "c"]);
    assert_eq!(module![diamond.clone(), diamond.clone()], diamond);
    assert_eq!(module![], Module::new());
    // a value is the same definition only as the same value
    let mk = || module![make::<i32>().named("a").from_value(1)];
    assert_eq!(module![mk(), mk()].bindings().len(), 2);
    // a function is the same definition wherever it is bound
    let stateless = || module![make::<i32>().named("a").from(|| 1)];
    assert_eq!(module![stateless(), stateless()].bindings().len(), 1);
    let text = diamond.to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    for (line, key) in lines.iter().zip(["i32@a", "i32@b", "i32@c"]) {
        assert!(line.contains(key), "{line} does not name {key}");
    }
}

fn kinds_and_names(module: &Module) -> String {
    let lines: Vec<String> = module
        .bindings()
        .iter()
        .map(|b| {
            let mut line = format!("{} {}", b.kind(), b.key().name().unwrap_or("-"));
            if !b.tags().is_empty() {
                line.push_str(&format!(" {}", tags_of(b).join(", ")));
            }
            line
        })
        .collect();
    lines.join("|")
}

#[test]
fn overridden_by() {
    let prod = make::<i32>().named("k").tagged(Repo::Prod).from_value(1);
    let dummy = make::<i32>().named("k").tagged(Repo::Dummy).from_value(2);
    let other = make::<i32>().named("other").from_value(3);
    let increment = modify::<i32>().named("k").by(|i: &i32| i + 1);
    let set = many::<i32>().named("s").add_value(1);
    let base = module![prod, dummy, other, increment, set];

    let test = make::<i32>().named("k").from_value(10);
    let double = modify::<i32>().named("k").by(|i: &i32| i * 2);
    let set2 = many::<i32>().named("s").add_value(2);
    let over = module![test, double, set2];

    let got = base.overridden_by(&over);
    // Every tagged variant of k is replaced; the modifications and the elements of both stay, in
    // order. The declaration of the set is the same definition in both modules, so it stays where
    // it is, where the Go port replaces it by the overriding one.
    assert_eq!(
        kinds_and_names(&got),
        "make other|modify k|set s|element s|make k|modify k|element s"
    );
    assert_eq!(
        got.overridden_by(&over),
        got,
        "overriding twice must change nothing"
    );
    assert_eq!(base.overridden_by(Module::new()), base);
    assert_eq!(Module::new().overridden_by(&base), base);
    assert_eq!(got.validate(), Ok(()));

    // a faulty definition is never dropped by an override
    let faulty = module![
        make::<i32>().named("k").from(|| 1).annotate_arg(0, "x"),
        many::<i32>().tagged(Repo::Prod),
    ];
    want_errors(
        "faulty definitions after an override",
        faulty.overridden_by(&over),
        2,
    );
    // a single component overriding a set leaves the elements behind, which is reported
    let single = module![
        make::<Set<i32>>()
            .named("s")
            .from_value(Set::<i32>::default())
    ];
    let errors = want_errors(
        "a set overridden by a single component",
        base.overridden_by(&single),
        1,
    );
    assert_eq!(errors[0].key, Some(DIKey::named::<Set<i32>>("s")));
}

#[test]
fn validate_reports_kind_conflicts() {
    let at_single = line!() + 1;
    let single = make::<Set<dyn Plugin>>().from_value(Set::<dyn Plugin>::default());
    let set = many::<dyn Plugin>().add_value(NamedPlugin("a"));
    let at_modify = line!() + 1;
    let modification = modify::<Set<dyn Plugin>>().by(|ps: &Set<dyn Plugin>| ps.clone());

    let errors = want_errors(
        "a set bound as a single component and modified",
        module![set.clone(), single, modification, set.clone()],
        2,
    );
    assert_eq!(errors[0].key, Some(DIKey::of::<Set<dyn Plugin>>()));
    assert_eq!(errors[0].origin.map(|o| o.line()), Some(at_single));
    assert_eq!(errors[1].key, Some(DIKey::of::<Set<dyn Plugin>>()));
    assert_eq!(errors[1].origin.map(|o| o.line()), Some(at_modify));
    want_valid(
        "modifying another key",
        module![set, modify::<dyn Plugin>().by(|p: Arc<dyn Plugin>| p)],
    );
    // several mistakes of one binding are several errors
    want_errors(
        "two mistakes of one binding",
        module![
            make::<i32>()
                .tagged((Repo::Prod, Repo::Dummy))
                .from(|| 1)
                .annotate_arg(0, "x")
        ],
        2,
    );
}

// ---- composition does not change its operands ----

#[derive(Clone, Copy)]
struct P(usize);
impl Axis for P {
    const NAME: &'static str = "p";
    const CHOICES: &'static [&'static str] = &["0", "1", "2"];
    fn index(self) -> usize {
        self.0
    }
}
#[derive(Clone, Copy)]
struct Q(usize);
impl Axis for Q {
    const NAME: &'static str = "q";
    const CHOICES: &'static [&'static str] = &["0", "1"];
    fn index(self) -> usize {
        self.0
    }
}
#[derive(Clone, Copy)]
struct R(usize);
impl Axis for R {
    const NAME: &'static str = "r";
    const CHOICES: &'static [&'static str] = &["0", "1"];
    fn index(self) -> usize {
        self.0
    }
}

fn contains(module: &Module, binding: &Binding) -> bool {
    module.bindings().contains(binding)
}

#[test]
fn composition_does_not_mutate_its_operands() {
    const STEPS: usize = 3000;
    const POOL_LIMIT: usize = 60;
    const POOL_KEPT: usize = 40;
    const MODULE_LIMIT: usize = 150;
    const CONTENT_EVERY: usize = 50;
    const CONTENT_AT: usize = 49;
    let mut r = Rng::new(11);
    let tags = |r: &mut Rng| -> Vec<Choice> {
        let mut out = Vec::new();
        if r.below(3) == 0 {
            out.push(Choice::of(P(r.below(3))));
        }
        if r.below(3) == 0 {
            out.push(Choice::of(Q(r.below(2))));
        }
        if r.below(3) == 0 {
            out.push(Choice::of(R(r.below(2))));
        }
        out
    };
    let name = |r: &mut Rng| format!("k{}", r.below(6));
    let definition = |r: &mut Rng| -> Module {
        match r.below(6) {
            0 | 1 => {
                let (n, t, v) = (name(r), tags(r), r.next_u64());
                module![make::<u64>().named(n).tagged(t).from_value(v)]
            }
            2 => {
                let (n, t) = (name(r), tags(r));
                module![modify::<u64>().named(n).tagged(t).by(|i: &u64| *i)]
            }
            3 => {
                let (n, t) = (name(r), tags(r));
                module![
                    many::<u64>()
                        .named(format!("{n}s"))
                        .add_value(1u64)
                        .tagged(t)
                        .add_value(2u64)
                ]
            }
            4 => {
                let n = name(r);
                module![
                    make::<u64>()
                        .named(n)
                        .from(|| 0u64)
                        .annotate_arg(0, "faulty")
                ]
            }
            _ => {
                let (n, alias) = (name(r), name(r));
                module![
                    make::<u64>()
                        .named(n)
                        .from_value(1u64)
                        .aliased_named::<u64, _>(format!("{alias}alias"))
                ]
            }
        }
    };

    struct Known {
        module: Module,
        bindings: Vec<Binding>,
        text: String,
    }
    let mut pool: Vec<Known> = Vec::new();
    let remember = |pool: &mut Vec<Known>, module: Module| {
        if module.bindings().len() <= MODULE_LIMIT {
            pool.push(Known {
                bindings: module.bindings().to_vec(),
                text: module.to_string(),
                module,
            });
        }
    };
    // which definitions, in which order: after every step; their content: every so often
    let check = |pool: &[Known], step: usize, what: &str| {
        let compare_text = step % CONTENT_EVERY == CONTENT_AT;
        for (i, known) in pool.iter().enumerate() {
            assert!(
                known.module.bindings() == known.bindings.as_slice()
                    && (!compare_text || known.module.to_string() == known.text),
                "after {what}, module {i} changed:\nwas\n{}\nis\n{}",
                known.text,
                known.module
            );
        }
    };

    remember(&mut pool, Module::new());
    for step in 0..STEPS {
        let pick = |r: &mut Rng, pool: &[Known]| pool[r.below(pool.len())].module.clone();
        match r.below(4) {
            0 => {
                let mut fresh = Module::new();
                for _ in 0..=r.below(4) {
                    fresh = fresh.with(definition(&mut r));
                }
                remember(&mut pool, fresh);
                check(&pool, step, "a module of definitions");
            }
            1 | 2 => {
                let (a, b, c) = (
                    pick(&mut r, &pool),
                    pick(&mut r, &pool),
                    pick(&mut r, &pool),
                );
                let u = module![a.clone(), b.clone()];
                for x in a.bindings().iter().chain(b.bindings()) {
                    assert!(contains(&u, x), "step {step}: the union lost a binding");
                }
                assert!(u.bindings().len() <= a.bindings().len() + b.bindings().len());
                assert_eq!(
                    module![u.clone(), a.clone(), b.clone()],
                    u,
                    "step {step}: the union is not the set of the bindings of its operands"
                );
                assert_eq!(
                    &u.bindings()[..a.bindings().len()],
                    a.bindings(),
                    "step {step}: the union does not start with its first operand"
                );
                assert_eq!(
                    module![module![a.clone(), b.clone()], c.clone()],
                    module![a, module![b, c]],
                    "step {step}: inclusion is not associative"
                );
                remember(&mut pool, u);
                check(&pool, step, "a union of modules");
            }
            _ => {
                let (a, o) = (pick(&mut r, &pool), pick(&mut r, &pool));
                let v = a.overridden_by(&o);
                let replaced: Vec<&DIKey> = o
                    .bindings()
                    .iter()
                    .filter(|x| matches!(x.kind(), BindingKind::Make | BindingKind::Set))
                    .map(Binding::key)
                    .collect();
                for x in o.bindings() {
                    assert!(
                        contains(&v, x),
                        "step {step}: the override lost a binding of the overriding module"
                    );
                }
                for x in a.bindings() {
                    let dropped = x.defects().is_empty()
                        && matches!(x.kind(), BindingKind::Make | BindingKind::Set)
                        && replaced.contains(&x.key())
                        && !contains(&o, x);
                    assert_ne!(
                        contains(&v, x),
                        dropped,
                        "step {step}: {x}: kept = {}, should be dropped = {dropped}",
                        contains(&v, x)
                    );
                }
                assert!(v.bindings().len() <= a.bindings().len() + o.bindings().len());
                assert_eq!(
                    v.overridden_by(&o),
                    v,
                    "step {step}: the override is not idempotent"
                );
                remember(&mut pool, v);
                check(&pool, step, "an override");
            }
        }
        if pool.len() > POOL_LIMIT {
            let tail = pool.split_off(pool.len() - POOL_KEPT);
            pool.truncate(1);
            pool.extend(tail);
        }
    }
}

/// Keys print their types without module paths, and the name after an `@`.
#[test]
fn key_names() {
    struct Pair<A, B>(A, B);
    let cases = [
        ("i32", DIKey::of::<i32>()),
        ("Logger@main", DIKey::named::<Logger>("main")),
        ("Set<dyn Repository>", DIKey::of::<Set<dyn Repository>>()),
        ("Subcontext<Logger>", DIKey::of::<Subcontext<Logger>>()),
        (
            "Pair<Vec<Logger>, Arc<dyn Repository>>@p",
            DIKey::named::<Pair<Vec<Logger>, Arc<dyn Repository>>>("p"),
        ),
    ];
    for (want, key) in cases {
        assert_eq!(key.to_string(), want);
    }
}

/// Annotations travel with a definition, are ignored by planning and are not shared between the
/// steps of the DSL.
#[test]
fn annotations() {
    #[derive(Debug, PartialEq)]
    struct Mark(&'static str);
    #[derive(Debug, PartialEq)]
    struct Side(&'static str);
    let bound = make::<i32>()
        .annotated(Mark("a"))
        .from_value(1)
        .annotated("c")
        .aliased_named::<i32, _>("alias");
    let m = module![bound.clone(), make::<String>().from_value("s".to_string())];
    let bs = m.bindings();
    assert_eq!(bs.len(), 3, "{m}");
    assert_eq!(bs[0].annotation::<Mark>(), Some(&Mark("a")));
    assert_eq!(bs[0].annotation::<&str>(), Some(&"c"));
    assert_eq!(bs[1].key(), &DIKey::named::<i32>("alias"));
    assert_eq!(
        bs[1].annotation::<Mark>(),
        None,
        "an alias carries annotations"
    );
    assert_eq!(
        bs[1].annotation::<&str>(),
        None,
        "an alias carries annotations"
    );
    assert_eq!(bs[2].annotation::<Mark>(), None);
    // every step is a value of its own
    let left = module![bound.clone().annotated(Side("left"))];
    let right = module![bound.clone().annotated(Side("right"))];
    assert_eq!(left.bindings()[0].annotation::<Side>(), Some(&Side("left")));
    assert_eq!(
        right.bindings()[0].annotation::<Side>(),
        Some(&Side("right"))
    );
    assert_eq!(module![bound].bindings()[0].annotation::<Side>(), None);
    // planning does not look at them
    assert_eq!(*value_of::<i32>(&m, (), DIKey::named::<i32>("alias")), 1);
    // an override replaces the definition, with its annotations
    let over = m.overridden_by(module![make::<i32>().from_value(2).annotated("new")]);
    for b in over.bindings() {
        if b.key() == &DIKey::of::<i32>() {
            assert_eq!(b.annotation::<&str>(), Some(&"new"));
            assert_eq!(b.annotation::<Mark>(), None);
        }
    }
    // composition keeps them
    let composed = module![module![m.clone()], make::<bool>().from_value(true)];
    assert_eq!(
        composed.bindings()[0].annotation::<Mark>(),
        Some(&Mark("a"))
    );
}

/// The axes of a module are those of its bindings and of the modules of its subcontexts.
#[test]
fn module_axes() {
    let inner = module![
        make::<String>()
            .tagged(Scene::Managed)
            .from_value("in".to_string())
    ];
    let m = module![
        make::<i32>().tagged(World::Mock).from_value(1),
        make_subcontext::<String>(inner),
        make::<i32>()
            .tagged((Repo::Dummy, World::Real))
            .from_value(2),
    ];
    let got: Vec<String> = m
        .axes()
        .iter()
        .map(|a| format!("{}={}", a.name(), a.choices().join("|")))
        .collect();
    assert_eq!(
        got,
        [
            "world=real|mock",
            "scene=managed|provided",
            "repo=prod|dummy"
        ]
    );
    assert!(Module::new().axes().is_empty());
    // a choice made from the axis as a value is the choice of the type
    let world = m.axes()[0];
    let ok = module![
        make::<i32>().tagged(World::Mock).from_value(1),
        make::<i32>().tagged(World::Real).from_value(2),
    ];
    let mock = world.choice("mock").expect("a choice of the axis");
    assert_eq!(mock, Choice::of(World::Mock));
    assert_eq!(*value_of::<i32>(&ok, mock, DIKey::of::<i32>()), 1);
    // and a name that is not a choice gives none
    assert_eq!(world.choice("virtual"), None);
}

#[test]
fn module_axes_leave_out_faulty_declarations() {
    let m = module![
        make::<i32>().tagged(World::Mock).from_value(1),
        make::<bool>().tagged(Nameless(0)).from_value(true),
    ];
    assert!(
        m.validate().is_err(),
        "the faulty axis is reported by validate"
    );
    let names: Vec<&str> = m.axes().iter().map(|a| a.name()).collect();
    assert_eq!(names, ["world"]);
}
