//! The examples of Gore's `example_test.go`, as tests of what they print.
//!
//! `ExampleFork` and `ExampleFactory` have their counterparts in `tests/fork.rs` and
//! `tests/factory.rs`.
#![cfg(feature = "macros")]

#[macro_use]
mod support;

use std::sync::Arc;

use drist::{
    Activation, Choice, DIKey, Error, Functoid, Injector, IssueKind, Lifecycle, Module, Roots, Set,
    StepKind, Subcontext, Verify, make, make_subcontext, many, modify, module,
};

// ---- a small application for the examples ----

trait Greeter: Send + Sync {
    fn greet(&self, name: &str) -> String;
}
interface_by_hand!(Greeter);

struct Polite {
    title: String,
}

impl Greeter for Polite {
    fn greet(&self, name: &str) -> String {
        format!("Good day, {} {name}", self.title)
    }
}

struct Casual;

impl Greeter for Casual {
    fn greet(&self, name: &str) -> String {
        format!("Hi {name}")
    }
}

fn new_polite(title: Arc<String>) -> Polite {
    Polite {
        title: title.to_string(),
    }
}

fn new_casual() -> Casual {
    Casual
}

struct Banner {
    text: String,
}

fn new_banner(greeter: &dyn Greeter) -> Banner {
    Banner {
        text: greeter.greet("Ada"),
    }
}

mod axes {
    axis_by_hand!(Style, "style", [Polite = "polite", Casual = "casual"]);
    axis_by_hand!(Formality, "formality", [Formal = "formal", Plain = "plain"]);
}
use axes::{Formality, Style};

fn greetings() -> Module {
    module![
        make::<dyn Greeter>()
            .tagged(Style::Polite)
            .from(new_polite)
            .annotate_arg(0, "title"),
        make::<dyn Greeter>().tagged(Style::Casual).from(new_casual),
        make::<String>()
            .named("title")
            .from_value("Countess".to_string()),
        make::<Banner>().from(new_banner),
    ]
}

/// The choices of an activation, in an order that does not depend on how it was built.
fn choices(activation: &Activation) -> Vec<String> {
    let mut out: Vec<String> = activation.choices().iter().map(Choice::to_string).collect();
    out.sort();
    out
}

/// A module describes every way to assemble the application; an activation picks one. Run
/// plans the parameters of the function, constructs them, calls the function and releases
/// everything.
#[test]
fn example_injector_run() {
    let injector = Injector::new();
    let mut out = Vec::new();
    for style in [Style::Polite, Style::Casual] {
        injector
            .run(&greetings(), style, |b: &Banner| out.push(b.text.clone()))
            .expect("a run");
    }
    assert_eq!(out, ["Good day, Countess Ada", "Hi Ada"]);
}

/// A plan is made from declarations alone and can be inspected before anything is
/// constructed. Only what the roots need is in it.
#[test]
fn example_injector_plan() {
    let plan = Injector::new()
        .plan(&greetings(), Style::Casual, Roots::of::<Banner>())
        .expect("a plan");
    let steps: Vec<(StepKind, DIKey, Vec<DIKey>)> = plan
        .steps()
        .iter()
        .map(|s| (s.kind(), s.key().clone(), s.dependencies().to_vec()))
        .collect();
    assert_eq!(
        steps,
        [
            (StepKind::Make, DIKey::of::<dyn Greeter>(), vec![]),
            (
                StepKind::Make,
                DIKey::of::<Banner>(),
                vec![DIKey::of::<dyn Greeter>()]
            ),
        ]
    );
}

/// Verification checks every activation at once and names one under which the module does not
/// work.
#[test]
fn example_injector_verify() {
    // a second axis, and a title that exists only where things are formal
    let module = greetings().overridden_by(module![
        make::<String>()
            .named("title")
            .tagged(Formality::Formal)
            .from_value("Countess".to_string())
    ]);
    let report = Injector::new().verify(&module, Roots::of::<Banner>());
    assert!(!report.ok());
    assert_eq!(report.failures.len(), 1, "{report}");
    let failure = &report.failures[0];
    assert_eq!(failure.issue.kind, IssueKind::MissingBinding);
    assert_eq!(failure.issue.key, DIKey::named::<String>("title"));
    let expected = ["formality:plain", "style:polite"];
    assert_eq!(choices(&failure.under), expected);
    assert_eq!(choices(&failure.counterexample), expected);

    // a combination that the application does not support is excluded, not ignored
    let report = Injector::new().verify_with(
        &module,
        Roots::of::<Banner>(),
        &Verify::new().exclude((Style::Polite, Formality::Plain)),
    );
    assert!(report.ok(), "{report}");
}

/// What a constructor acquires is released when the locator is closed, in the reverse order.
#[test]
fn example_make_from_resource() {
    let out = support::Journal::new();
    let open = |name: &'static str| {
        let out = out.clone();
        move || {
            out.write(format!("open {name}"));
            let out = out.clone();
            Lifecycle::new(name.to_string(), move || out.write(format!("close {name}")))
        }
    };
    let (database, cache) = (open("database"), open("cache"));
    let module = module![
        make::<String>().named("database").from(database),
        make::<String>()
            .named("cache")
            .from(cache)
            .add_dependency_named::<String>("database"),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&module, (), Roots::named::<String>("cache"))
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    let cache = locator.get_named::<String>("cache").expect("the root");
    out.write(format!("using {cache}"));
    locator.close().expect("the releases succeed");
    assert_eq!(
        out.take(),
        [
            "open database",
            "open cache",
            "using cache",
            "close cache",
            "close database"
        ]
    );
}

/// The elements of a set are bound one by one, each under its own condition.
#[test]
fn example_many() {
    let module = module![
        many::<String>()
            .add_value("always".to_string())
            .add_value("only polite".to_string())
            .tagged(Style::Polite)
            .add(|g: &dyn Greeter| g.greet("set")),
        greetings(),
    ];
    let joined = Injector::new()
        .run(&module, Style::Casual, |all: &Set<String>| {
            all.iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .expect("a run");
    assert_eq!(joined, "always | Hi set");
}

/// The set includes the casual greeter only when the application also needs it.
#[test]
fn example_set_weak() {
    let module = module![
        make::<Casual>().from_value(Casual),
        many::<dyn Greeter>().weak::<Casual, _>(),
    ];
    let injector = Injector::new();
    let count = injector
        .run(&module, (), |gs: &Set<dyn Greeter>| gs.len())
        .expect("a run");
    assert_eq!(count, 0);
    let greeting = injector
        .run(&module, (), |gs: &Set<dyn Greeter>, _: &Casual| {
            gs[0].greet("Ada")
        })
        .expect("a run");
    assert_eq!(greeting, "Hi Ada");
}

/// A modification transforms a component after it was made, wherever it was bound. It names
/// its dependencies like a constructor does; its first parameter is the component.
#[test]
fn example_modify() {
    let shout = Functoid::of(|b: &Banner, title: &String| Banner {
        text: format!("{} ({title})", b.text.to_uppercase()),
    })
    .annotate_arg(1, "title");
    let module = module![greetings(), modify::<Banner>().by(shout)];
    let text = Injector::new()
        .run(&module, Style::Casual, |b: &Banner| b.text.clone())
        .expect("a run");
    assert_eq!(text, "HI ADA (Countess)");
}

struct Visitor(String);

struct Welcome {
    text: String,
}

/// A subcontext makes its component anew for every run, from a module of its own and from what
/// the caller passes; what that module does not bind is shared with the application.
#[test]
fn example_subcontext() {
    let per_visit = module![
        make::<Welcome>().from(|g: &dyn Greeter, v: &Visitor| Welcome {
            text: g.greet(&v.0)
        })
    ];
    let module = module![
        greetings(),
        make_subcontext::<Welcome>(per_visit).local::<Visitor>()
    ];
    let mut out = Vec::new();
    let result = Injector::new()
        .run(&module, Style::Casual, |visit: &Subcontext<Welcome>| {
            for v in ["Ada", "Alan"] {
                visit
                    .provide(Visitor(v.to_string()))
                    .run(|w| out.push(w.text.clone()))?;
            }
            Ok::<(), Error>(())
        })
        .expect("a run");
    result.expect("the runs");
    assert_eq!(out, ["Hi Ada", "Hi Alan"]);
}

struct Replication {
    from: String,
    to: String,
}

/// The dependencies of a constructor, named on its fields.
#[derive(drist::Component)]
struct Databases {
    #[id("primary")]
    primary: String,
    #[id("replica")]
    replica: String,
}

/// A named dependency is declared on the binding, or by a struct whose fields name it.
#[test]
fn example_annotate_arg() {
    let by_position = |primary: &String, replica: &String| Replication {
        from: primary.clone(),
        to: replica.clone(),
    };
    let by_struct = |dbs: &Databases| Replication {
        from: dbs.primary.clone(),
        to: dbs.replica.clone(),
    };
    let module = module![
        make::<String>()
            .named("primary")
            .from_value("db-1".to_string()),
        make::<String>()
            .named("replica")
            .from_value("db-2".to_string()),
        make::<Replication>()
            .from(by_position)
            .annotate_arg(0, "primary")
            .annotate_arg(1, "replica"),
        make::<Databases>(),
        make::<Replication>().named("by-struct").from(by_struct),
    ];
    let lines = Injector::new()
        .run(
            &module,
            (),
            Functoid::of(|a: &Replication, b: &Replication| {
                [
                    format!("{} -> {}", a.from, a.to),
                    format!("{} -> {}", b.from, b.to),
                ]
            })
            .annotate_arg(1, "by-struct"),
        )
        .expect("a run");
    assert_eq!(lines, ["db-1 -> db-2", "db-1 -> db-2"]);
}

struct Fake(Casual);

impl Greeter for Fake {
    fn greet(&self, name: &str) -> String {
        self.0.greet(name)
    }
}

/// A test replaces what it has to. The override replaces every binding of the key, whatever
/// its condition.
#[test]
fn example_module_overridden_by() {
    let for_test =
        greetings().overridden_by(module![make::<dyn Greeter>().from_value(Fake(Casual))]);
    // no activation is needed any more: nothing depends on the style
    let text = Injector::new()
        .run(&for_test, (), |b: &Banner| b.text.clone())
        .expect("a run");
    assert_eq!(text, "Hi Ada");
}

/// Functoids compose: the result declares everything that its parts need.
#[test]
fn example_map2() {
    let length = Functoid::of(|b: &Banner| b.text.len());
    let title = Functoid::<Arc<String>>::identity().annotate_arg(0, "title");
    let summary = length.map2(title, |n, t| format!("{n} characters for the {t}"));
    assert_eq!(
        summary.dependencies(),
        [DIKey::of::<Banner>(), DIKey::named::<String>("title")]
    );
    let module = module![greetings(), make::<String>().from(summary)];
    let text = Injector::new()
        .run(&module, Style::Casual, |s: &String| s.clone())
        .expect("a run");
    assert_eq!(text, "6 characters for the Countess");
}

/// Mistakes in definitions do not panic. They are reported, with the place of the definition,
/// when the module is validated, planned or verified. (The mistakes of the Go example, a
/// constructor of another type and a choice that the axis does not have, are compile errors
/// here.)
#[test]
fn example_module_validate() {
    let module = module![
        // new_banner has one parameter
        make::<Banner>().from(new_banner).annotate_arg(1, "x"),
        // one binding cannot have two choices of one axis
        make::<Banner>()
            .tagged((Style::Polite, Style::Casual))
            .from(new_banner),
    ];
    let errors = module.validate().expect_err("two mistakes");
    assert_eq!(errors.0.len(), 2, "{errors}");
    assert_eq!(errors.0[0].key, Some(DIKey::of::<Banner>()));
    assert!(errors.0.iter().all(|e| e.origin.is_some()), "{errors}");
}
