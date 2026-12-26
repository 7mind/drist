//! The macros and the injector together: a derived component is built from the components of its
//! fields, under the choice of a derived axis.
#![cfg(feature = "macros")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drist::{Axis, Component, DIKey, Error, Injector, IssueKind, Roots, make, module};

#[drist::interface]
trait Clock: Send + Sync {
    fn now(&self) -> u64;
}

struct Fixed(u64);

impl Clock for Fixed {
    fn now(&self) -> u64 {
        self.0
    }
}

#[derive(Clone)]
struct Config {
    url: String,
}

#[derive(Component)]
struct Service {
    clock: Arc<dyn Clock>,
    config: Config,
    #[id("greeting")]
    greeting: String,
    #[default]
    hits: AtomicUsize,
}

#[derive(Clone, Copy, Axis)]
enum Mode {
    Live,
    Test,
}

fn app() -> drist::Module {
    module![
        make::<dyn Clock>().tagged(Mode::Test).from(|| Fixed(7)),
        make::<dyn Clock>().tagged(Mode::Live).from(|| Fixed(0)),
        make::<Config>().from_value(Config {
            url: "db".to_string()
        }),
        make::<String>()
            .named("greeting")
            .from_value("hello".to_string()),
        make::<Service>(),
    ]
}

#[test]
fn a_derived_component_is_built_from_the_components_of_its_fields() {
    let read = |service: &Service| {
        (
            service.clock.now(),
            service.config.url.clone(),
            service.greeting.clone(),
            service.hits.load(Ordering::SeqCst),
        )
    };
    let injector = Injector::new();
    assert_eq!(
        injector
            .run(&app(), Mode::Test, read)
            .expect("the test assembly"),
        (7, "db".into(), "hello".into(), 0)
    );
    assert_eq!(
        injector
            .run(&app(), Mode::Live, read)
            .expect("the live assembly")
            .0,
        0
    );
    assert!(injector.verify(&app(), Roots::of::<Service>()).ok());
}

#[test]
fn a_field_that_is_an_arc_shares_the_component_and_another_field_clones_it() {
    let injector = Injector::new();
    let plan = injector
        .plan(
            &app(),
            Mode::Test,
            Roots::of::<Service>().and::<dyn Clock>(),
        )
        .expect("a plan");
    let locator = injector.produce(&plan).expect("a locator");
    let (service, clock) = (
        locator.get::<Service>().expect("a root"),
        locator.get::<dyn Clock>().expect("a root"),
    );
    assert!(Arc::ptr_eq(&service.clock, &clock));
}

#[test]
fn a_named_field_asks_for_the_named_component() {
    let unnamed = module![
        make::<dyn Clock>().from(|| Fixed(1)),
        make::<Config>().from_value(Config { url: String::new() }),
        make::<String>().from_value("not the greeting".to_string()),
        make::<Service>(),
    ];
    let Err(Error::Planning(error)) = Injector::new().plan(&unnamed, (), Roots::of::<Service>())
    else {
        panic!("the unnamed String served as the greeting");
    };
    assert_eq!(error.issues.len(), 1);
    assert_eq!(error.issues[0].kind, IssueKind::MissingBinding);
    assert_eq!(error.issues[0].key, DIKey::named::<String>("greeting"));
}
