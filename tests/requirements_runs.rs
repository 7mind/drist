//! Requirements of runs and of releases that no other test held: what a release reports, what is
//! awaited before a panic continues, and how a closed parent is told apart.

#[path = "support/executor.rs"]
mod executor;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use drist::{
    AsyncLifecycle, Error, Injector, Lifecycle, Locator, LookupError, Module, PanicError,
    ProvisioningFailure, ReleaseFailure, Roots, Subcontext, SubcontextError, make, make_subcontext,
    module,
};
use executor::{block_on, yield_now};

#[derive(Debug)]
struct Boom;

impl std::fmt::Display for Boom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("boom")
    }
}

impl std::error::Error for Boom {}

struct Handler;
struct Part;

#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Vec<&'static str>>>);

impl Journal {
    fn write(&self, line: &'static str) {
        self.0
            .lock()
            .expect("the journal is not poisoned")
            .push(line);
    }

    fn lines(&self) -> Vec<&'static str> {
        self.0.lock().expect("the journal is not poisoned").clone()
    }
}

/// A part of a run whose asynchronous release suspends before it writes "released".
fn released_part(journal: &Journal) -> Module {
    let journal = journal.clone();
    module![make::<Part>().from(move || {
        let journal = journal.clone();
        AsyncLifecycle::new(Part, move || async move {
            yield_now().await;
            journal.write("released");
        })
    })]
}

/// The locator of a module whose root is the subcontext of `Handler`.
fn locator_of(app: &Module) -> Locator {
    let injector = Injector::new();
    let plan = injector
        .plan(app, (), Roots::of::<Subcontext<Handler>>())
        .expect("the module plans");
    injector.produce(&plan).expect("the module produces")
}

#[test]
fn a_run_whose_release_fails_returns_the_failure() {
    let per_run =
        module![make::<Handler>().from(|| Lifecycle::new(Handler, || Err::<(), _>(Boom)))];
    let app = module![make_subcontext::<Handler>(per_run)];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    let outcome = handlers.run(|_| 7);
    assert!(matches!(outcome, Err(Error::Release(_))), "{outcome:?}");
}

#[test]
fn an_asynchronous_run_whose_release_fails_returns_the_failure() {
    let per_run = module![
        make::<Handler>()
            .from(|| { AsyncLifecycle::new(Handler, || async { Err::<(), _>(Boom) }) })
    ];
    let app = module![make_subcontext::<Handler>(per_run)];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    let outcome = block_on(handlers.run_async(|_| async { 7 }));
    assert!(matches!(outcome, Err(Error::Release(_))), "{outcome:?}");
}

#[test]
fn a_panic_of_the_function_of_run_async_continues_after_the_asynchronous_releases() {
    let journal = Journal::default();
    let per_run = released_part(&journal).with(make::<Handler>().from(|_: Arc<Part>| Handler));
    let app = module![make_subcontext::<Handler>(per_run)];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        block_on(handlers.run_async(|_| async {
            panic!("the function of the run");
        }))
    }));
    assert!(outcome.is_err(), "the panic continues");
    assert_eq!(journal.lines(), ["released"]);
}

#[test]
fn a_panic_of_the_extractor_continues_after_the_asynchronous_releases() {
    let journal = Journal::default();
    let app = module![
        make_subcontext::<Handler>(released_part(&journal))
            .extract_with(|_: Arc<Part>| -> Handler { panic!("the extractor") })
    ];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        block_on(handlers.run_async(|_| async {}))
    }));
    assert!(outcome.is_err(), "the panic continues");
    assert_eq!(journal.lines(), ["released"]);
}

#[test]
fn what_the_extractor_acquired_is_released_with_the_run() {
    let journal = Journal::default();
    let written = journal.clone();
    let app = module![
        make_subcontext::<Handler>(module![make::<Part>().from(|| Part)]).extract_with(
            move |_: &Part| {
                let journal = written.clone();
                Lifecycle::new(Handler, move || journal.write("released"))
            }
        )
    ];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    handlers.run(|_| ()).expect("the run succeeds");
    assert_eq!(journal.lines(), ["released"]);
}

#[test]
fn a_run_of_a_subcontext_whose_locator_was_closed_is_refused() {
    let app = module![make_subcontext::<Handler>(module![
        make::<Handler>().from(|| Handler)
    ])];
    let locator = locator_of(&app);
    let handlers = locator
        .get::<Subcontext<Handler>>()
        .expect("the subcontext was made");
    // a child keeps the closed locator alive, so that only its being closed refuses the run
    let child_injector = Injector::inherit(&locator);
    let nothing = child_injector
        .plan(&Module::new(), (), Roots::default())
        .expect("an empty plan");
    let child = child_injector
        .produce(&nothing)
        .expect("the child produces");
    locator.close().expect("the locator closes");
    let outcome = handlers.run(|_| ());
    assert!(
        matches!(
            outcome,
            Err(Error::Subcontext(SubcontextError::Closed { .. }))
        ),
        "{outcome:?}"
    );
    drop(child);
}

#[test]
fn an_asynchronous_release_that_fails_fails_run_async() {
    let app =
        module![make::<Part>().from(|| AsyncLifecycle::new(Part, || async { Err::<(), _>(Boom) }))];
    let outcome = block_on(Injector::new().run_async(&app, (), |_: Arc<Part>| async { 7 }));
    assert!(matches!(outcome, Err(Error::Release(_))), "{outcome:?}");
}

#[test]
fn a_component_of_a_closed_parent_is_gone_not_missing() {
    let parent_module = module![make::<Part>().from(|| Part)];
    let injector = Injector::new();
    let parent = injector
        .produce(
            &injector
                .plan(&parent_module, (), Roots::of::<Part>())
                .expect("the parent plans"),
        )
        .expect("the parent produces");
    let child_injector = Injector::inherit(&parent);
    let child = child_injector
        .produce(
            &child_injector
                .plan(&Module::new(), (), Roots::default())
                .expect("an empty plan"),
        )
        .expect("the child produces");
    assert!(child.get::<Part>().is_ok(), "the child sees the parent");
    parent.close().expect("the parent closes");
    assert!(
        matches!(child.get::<Part>(), Err(LookupError::Closed)),
        "{:?}",
        child.get::<Part>().err()
    );
}

#[test]
fn an_asynchronous_release_makes_a_resource_asynchronous() {
    let app = module![make::<Part>().from_resource(|| Part, |_: Arc<Part>| async {})];
    let injector = Injector::new();
    let plan = injector
        .plan(&app, (), Roots::of::<Part>())
        .expect("the module plans");
    assert!(plan.is_async());
    let refused = injector.produce(&plan).err().map(|error| error.failure);
    assert!(
        matches!(refused, Some(ProvisioningFailure::Asynchronous { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_release_that_panics_with_a_formatted_text_keeps_the_text() {
    let code = 7;
    let app = module![
        make::<Part>()
            .from(move || { Lifecycle::new(Part, move || -> () { panic!("release {code}") }) })
    ];
    let injector = Injector::new();
    let locator = injector
        .produce(
            &injector
                .plan(&app, (), Roots::of::<Part>())
                .expect("the module plans"),
        )
        .expect("the module produces");
    let errors = locator.close().expect_err("the release panics").0;
    let message = match &errors[..] {
        [error] => match &error.failure {
            ReleaseFailure::Failed(cause) => cause
                .downcast_ref::<PanicError>()
                .map(|panic| panic.message().to_string()),
            _ => None,
        },
        _ => None,
    };
    assert_eq!(message.as_deref(), Some("release 7"));
}
