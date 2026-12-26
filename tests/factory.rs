//! Assisted injection: a component that is a function, made from a constructor whose first
//! parameters come from the object graph and whose last ones come from the caller.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drist::{DIKey, Error, Injector, IssueKind, Roots, make, module};

struct Greeter {
    greeting: String,
}

struct Signature {
    name: String,
}

#[derive(Debug, PartialEq)]
struct Letter {
    text: String,
}

impl Letter {
    fn new(greeter: &Greeter, recipient: String) -> Letter {
        Letter {
            text: format!("{}, {recipient}!", greeter.greeting),
        }
    }

    fn signed(
        greeter: &Greeter,
        signature: Arc<Signature>,
        recipient: String,
        copies: usize,
    ) -> Vec<Letter> {
        let text = format!("{}, {recipient}! {}", greeter.greeting, signature.name);
        (0..copies).map(|_| Letter { text: text.clone() }).collect()
    }
}

type LetterWriter = dyn Fn(String) -> Letter + Send + Sync;
type Copier = dyn Fn(String, usize) -> Vec<Letter> + Send + Sync;

fn greeter() -> Greeter {
    Greeter {
        greeting: "Hello".to_string(),
    }
}

#[test]
fn the_caller_supplies_the_last_arguments_and_the_graph_the_first() {
    let app = module![
        make::<Greeter>().from(greeter),
        make::<Signature>().from(|| Signature {
            name: "The team".to_string()
        }),
        make::<LetterWriter>().from_factory(Letter::new),
        make::<Copier>().from_factory(Letter::signed),
    ];
    let (one, many) = Injector::new()
        .run(&app, (), |write: Arc<LetterWriter>, copy: Arc<Copier>| {
            (write("Ada".to_string()), copy("Bob".to_string(), 2))
        })
        .expect("the factories");
    assert_eq!(one.text, "Hello, Ada!");
    assert_eq!(many.len(), 2);
    assert_eq!(many[0].text, "Hello, Bob! The team");
}

#[test]
fn what_a_factory_needs_is_planned_and_made_once() {
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let app = module![
        make::<Greeter>().from(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            greeter()
        }),
        make::<LetterWriter>().from_factory(Letter::new),
    ];
    let injector = Injector::new();
    let plan = injector
        .plan(&app, (), Roots::of::<LetterWriter>())
        .expect("a plan");
    let step = plan
        .step(&DIKey::of::<LetterWriter>())
        .expect("the step of the factory");
    assert_eq!(step.dependencies(), [DIKey::of::<Greeter>()]);

    let locator = injector.produce(&plan).expect("a locator");
    let write = locator.get::<LetterWriter>().expect("the factory");
    let letters: Vec<Letter> = ["Ada", "Bob", "Eve"]
        .iter()
        .map(|name| write(name.to_string()))
        .collect();
    assert_eq!(letters.len(), 3);
    assert_eq!(
        made.load(Ordering::SeqCst),
        1,
        "the dependency of a factory is made with the factory, not per call"
    );

    // without what it needs, the factory cannot be planned
    let alone = module![make::<LetterWriter>().from_factory(Letter::new)];
    let Err(Error::Planning(error)) = injector.plan(&alone, (), Roots::of::<LetterWriter>()) else {
        panic!("a factory without its dependency was planned");
    };
    assert_eq!(error.issues[0].kind, IssueKind::MissingBinding);
    assert_eq!(error.issues[0].key, DIKey::of::<Greeter>());
}

#[test]
fn a_factory_may_be_a_closure_fail_and_be_borrowed() {
    type Parser = dyn Fn(String) -> Result<usize, std::num::ParseIntError> + Send + Sync;
    let offset = 40;
    let app = module![
        make::<Greeter>().from(greeter),
        // a closure with state, no dependency, and a result that can fail
        make::<Parser>()
            .from_factory(move |text: String| text.parse::<usize>().map(|n| n + offset)),
        make::<LetterWriter>().from_factory(|greeter: Arc<Greeter>, recipient: String| Letter {
            text: format!("{} {recipient}", greeter.greeting),
        }),
    ];
    let outcome = Injector::new().run(
        &app,
        (),
        |parse: &(dyn Fn(String) -> Result<usize, std::num::ParseIntError> + Send + Sync),
         write: &LetterWriterRef<'_>| {
            (
                parse("2".to_string()),
                parse("two".to_string()).is_err(),
                write("Ada".to_string()).text,
            )
        },
    );
    assert_eq!(
        outcome.expect("the factories"),
        (Ok(42), true, "Hello Ada".to_string())
    );
}

/// A function type behind an alias is borrowed when the alias has a lifetime of its own.
type LetterWriterRef<'a> = dyn Fn(String) -> Letter + Send + Sync + 'a;

#[test]
fn the_same_factory_definition_is_one_binding() {
    let definitions = || module![make::<LetterWriter>().from_factory(Letter::new)];
    assert_eq!(module![definitions(), definitions()].bindings().len(), 1);
    // a factory of a function and the function as a constructor are different things
    let plain = make::<Letter>().from(|greeter: &Greeter| Letter::new(greeter, String::new()));
    assert_eq!(module![definitions(), plain].bindings().len(), 2);
}
