//! The cases of `docs/activation-semantics.md`, written as modules and planned: which binding is
//! selected, sets, modifications, weak references, reachability, unbound keys, subcontexts,
//! partial activations and verification.
//!
//! Run it with `cargo run --example readme_activation`. It asserts every outcome and prints the
//! reports that the document quotes.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drist::{
    Activation, Axis, Bound, Error, Injector, IntoChoices, IssueKind, Locator, Module, Roots, Set,
    Subcontext, Verify, make, make_subcontext, many, modify, module,
};

// ---- axes ----

#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

#[derive(Clone, Copy, Axis)]
enum Mode {
    Prod,
    Test,
}

#[derive(Clone, Copy, Axis)]
enum Style {
    Normal,
    Caps,
}

#[derive(Clone, Copy, Axis)]
enum World {
    Real,
    Mock,
}

#[derive(Clone, Copy, Axis)]
enum A {
    #[axis(rename = "1")]
    One,
    #[axis(rename = "2")]
    Two,
}

#[derive(Clone, Copy, Axis)]
enum B {
    #[axis(rename = "1")]
    One,
    #[axis(rename = "2")]
    Two,
}

#[derive(Clone, Copy, Axis)]
enum C {
    #[axis(rename = "1")]
    One,
}

// ---- selecting the definition of a key ----

/// The component whose binding is selected; it carries the name of that binding.
struct Chosen(&'static str);

/// A binding of `Chosen` under the given tags.
fn binding(name: &'static str, tags: impl IntoChoices) -> Bound<Chosen> {
    make::<Chosen>().tagged(tags).from_value(Chosen(name))
}

/// Plans `Chosen` under an activation and constructs it: the name of the selected binding, or
/// the kind of the first planning failure.
fn outcome(module: &Module, activation: impl Into<Activation>) -> String {
    match Injector::new().run(module, activation, |chosen: &Chosen| chosen.0) {
        Ok(name) => name.to_string(),
        Err(Error::Planning(error)) => error.issues[0].kind.to_string(),
        Err(other) => panic!("only planning can fail here: {other}"),
    }
}

fn selection() {
    let default = module![binding("untagged", ()), binding("prod", Repo::Prod)];
    assert_eq!(outcome(&default, Repo::Prod), "prod");
    assert_eq!(outcome(&default, Repo::Dummy), "untagged");
    assert_eq!(outcome(&default, ()), "conflicting bindings");

    let sole = module![binding("prod+prod", (Repo::Prod, Mode::Prod))];
    assert_eq!(outcome(&sole, ()), "prod+prod");
    assert_eq!(outcome(&sole, Repo::Prod), "prod+prod");
    assert_eq!(outcome(&sole, Mode::Prod), "prod+prod");

    let specific = module![
        binding("test", Mode::Test),
        binding("prod", Mode::Prod),
        binding("prod+caps", (Mode::Prod, Style::Caps)),
    ];
    assert_eq!(outcome(&specific, (Mode::Prod, Style::Caps)), "prod+caps");
    assert_eq!(outcome(&specific, Style::Normal), "conflicting bindings");

    let crossed = module![
        binding("a1", A::One),
        binding("a2", A::Two),
        binding("b1", B::One),
        binding("b2", B::Two),
    ];
    assert_eq!(outcome(&crossed, (A::Two, B::Two)), "conflicting bindings");

    let two_defaults = module![binding("first", ()), binding("second", ())];
    assert_eq!(outcome(&two_defaults, Repo::Prod), "conflicting bindings");

    // more tags are not more specific: neither set of tags includes the other
    let counted = module![binding("a1+b1", (A::One, B::One)), binding("c1", C::One)];
    assert_eq!(
        outcome(&counted, (A::One, B::One, C::One)),
        "conflicting bindings"
    );
}

// ---- sets and modifications ----

struct Check(&'static str);

fn checks() -> Module {
    module![
        many::<Check>()
            .add(|| Check("always"))
            .add(|| Check("prod"))
            .tagged(Repo::Prod)
            .add(|| Check("test"))
            .tagged(Mode::Test),
    ]
}

/// The names of the members of the set of checks, or the kind of the planning failure.
fn members(
    module: &Module,
    activation: impl Into<Activation>,
) -> Result<Vec<&'static str>, IssueKind> {
    let names = |checks: &Set<Check>| checks.iter().map(|check| check.0).collect();
    Injector::new()
        .run(module, activation, names)
        .map_err(|error| match error {
            Error::Planning(error) => error.issues[0].kind,
            other => panic!("only planning can fail here: {other}"),
        })
}

fn sets() {
    let checks = checks();
    assert_eq!(
        members(&checks, (Repo::Prod, Mode::Test)),
        Ok(vec!["always", "prod", "test"])
    );
    assert_eq!(
        members(&checks, (Repo::Dummy, Mode::Prod)),
        Ok(vec!["always"])
    );
    assert_eq!(members(&checks, Repo::Prod), Err(IssueKind::UnsetAxis));
}

struct Greeting(String);

fn greeting() -> Module {
    module![
        make::<Greeting>().from(|| Greeting("hello".to_string())),
        modify::<Greeting>().by(|g: &Greeting| Greeting(format!("{}, world", g.0))),
        modify::<Greeting>()
            .tagged(Style::Caps)
            .by(|g: &Greeting| Greeting(g.0.to_uppercase())),
    ]
}

fn greet(module: &Module, activation: impl Into<Activation>) -> Result<String, IssueKind> {
    Injector::new()
        .run(module, activation, |g: &Greeting| g.0.clone())
        .map_err(|error| match error {
            Error::Planning(error) => error.issues[0].kind,
            other => panic!("only planning can fail here: {other}"),
        })
}

fn modifications() {
    let greeting = greeting();
    assert_eq!(
        greet(&greeting, Style::Caps),
        Ok("HELLO, WORLD".to_string())
    );
    assert_eq!(
        greet(&greeting, Style::Normal),
        Ok("hello, world".to_string())
    );
    assert_eq!(greet(&greeting, ()), Err(IssueKind::UnsetAxis));

    let alone = module![modify::<Greeting>().by(|g: &Greeting| Greeting(g.0.clone()))];
    assert_eq!(
        greet(&alone, ()),
        Err(IssueKind::ModificationWithoutBinding)
    );
}

// ---- reachability ----

struct Server;
struct Database;
struct Reports;

fn reachability() {
    let module = module![
        make::<Server>().from(|_: &Database| Server),
        make::<Reports>().from(|| Reports),
        make::<Reports>().from(|_: &Database| Reports),
    ];
    // the two bindings of Reports conflict, but nothing reaches them
    let error = match Injector::new().plan(&module, (), Roots::of::<Server>()) {
        Err(Error::Planning(error)) => error,
        other => panic!("Database is missing: {other:?}"),
    };
    let kinds: Vec<IssueKind> = error.issues.iter().map(|issue| issue.kind).collect();
    assert_eq!(kinds, [IssueKind::MissingBinding]);

    // with both roots, both failures are reported
    let both = Roots::of::<Server>().and::<Reports>();
    let error = match Injector::new().plan(&module, (), both) {
        Err(Error::Planning(error)) => error,
        other => panic!("two failures: {other:?}"),
    };
    let kinds: Vec<IssueKind> = error.issues.iter().map(|issue| issue.kind).collect();
    assert_eq!(
        kinds,
        [IssueKind::MissingBinding, IssueKind::ConflictingBindings]
    );
}

// ---- weak references ----

#[drist::interface]
trait Route: Send + Sync {
    fn path(&self) -> &'static str;
}

struct Health;
struct AdminApi;

impl Route for Health {
    fn path(&self) -> &'static str {
        "/health"
    }
}

impl Route for AdminApi {
    fn path(&self) -> &'static str {
        "/admin"
    }
}

struct Http {
    routes: Arc<Set<dyn Route>>,
}

fn http() -> Module {
    module![
        make::<Health>().from(|| Health),
        make::<AdminApi>().from(|| AdminApi),
        many::<dyn Route>()
            .add_ref::<Health, _>()
            .weak::<AdminApi, _>(),
        make::<Http>().from(|routes: Arc<Set<dyn Route>>| Http { routes }),
    ]
}

fn paths(http: &Http) -> Vec<&'static str> {
    http.routes.iter().map(|route| route.path()).collect()
}

fn weak_references() {
    let injector = Injector::new();
    let alone = injector.run(&http(), (), |http: &Http| paths(http));
    assert_eq!(alone.expect("plans"), ["/health"]);

    let with_admin = injector.run(&http(), (), |http: &Http, admin: Arc<AdminApi>| {
        let member = Arc::clone(&http.routes[1]);
        (
            paths(http),
            Arc::ptr_eq(&(admin as Arc<dyn Route>), &member),
        )
    });
    assert_eq!(
        with_admin.expect("plans"),
        (vec!["/health", "/admin"], true)
    );

    // a missing or ambiguous target that only weak references mention is harmless
    struct Missing;
    impl Route for Missing {
        fn path(&self) -> &'static str {
            "/missing"
        }
    }
    let harmless = module![
        http(),
        many::<dyn Route>().weak::<Missing, _>(),
        make::<AdminApi>().tagged(Repo::Prod).from(|| AdminApi),
    ];
    let routes = injector.run(&harmless, (), |http: &Http| paths(http));
    assert_eq!(routes.expect("plans"), ["/health"]);

    // an unset axis of the weak element itself is still an error on a reached set
    let tagged = module![
        http(),
        many::<dyn Route>().weak::<Missing, _>().tagged(World::Real)
    ];
    let error = injector.run(&tagged, (), |http: &Http| paths(http));
    assert!(matches!(error, Err(Error::Planning(e)) if e.issues[0].kind == IssueKind::UnsetAxis));
}

// ---- unbound keys ----

/// A locator with every component of a module: the parent of another injector.
fn parent_with(module: Module) -> Locator {
    let injector = Injector::new();
    let roots = Roots::keys_of(module.keys());
    let plan = injector.plan(&module, (), roots).expect("plans");
    injector.produce(&plan).expect("constructs")
}

fn unbound_keys() {
    let module = module![make::<Server>().from(|_: &Database| Server)];
    let injector = Injector::new();
    let error = match injector.plan(&module, (), Roots::of::<Server>()) {
        Err(Error::Planning(error)) => error,
        other => panic!("Database is missing: {other:?}"),
    };
    let path: Vec<String> = error.issues[0]
        .path
        .iter()
        .map(|key| key.to_string())
        .collect();
    assert_eq!(path, ["Server", "Database"]);

    // a parent locator that has the key makes it an import
    let parent = parent_with(module![make::<Database>().from(|| Database)]);
    let child = Injector::inherit(&parent);
    let plan = child
        .plan(&module, (), Roots::of::<Server>())
        .expect("Database is imported");
    assert_eq!(plan.imports().len(), 1);

    // verification takes keys that will come from outside
    let report = injector.verify_with(
        &module,
        Roots::of::<Server>(),
        &Verify::new().provided::<Database>(),
    );
    assert!(report.ok(), "{report}");
}

// ---- subcontexts ----

struct Request(u32);

struct Handler {
    database: Arc<Database>,
    request: Arc<Request>,
}

fn subcontexts() {
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&connections);
    let requests = module![
        make::<Handler>()
            .from(|database: Arc<Database>, request: Arc<Request>| Handler { database, request })
    ];
    let app = module![
        make::<Database>().from(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Database
        }),
        make_subcontext::<Handler>(requests).local::<Request>(),
    ];
    let handled = Injector::new().run(&app, (), |handlers: Arc<Subcontext<Handler>>| {
        let mut seen = Vec::new();
        let mut databases = Vec::new();
        for id in [1, 2] {
            let (number, database) = handlers
                .provide(Request(id))
                .run(|handler| (handler.request.0, Arc::clone(&handler.database)))
                .expect("a run needs nothing else");
            seen.push(number);
            databases.push(database);
        }
        (seen, Arc::ptr_eq(&databases[0], &databases[1]))
    });
    assert_eq!(handled.expect("plans"), (vec![1, 2], true));
    assert_eq!(connections.load(Ordering::SeqCst), 1);

    // what a run needs and nobody binds is found before the first run
    let requests = module![
        make::<Handler>()
            .from(|database: Arc<Database>, request: Arc<Request>| Handler { database, request })
    ];
    let broken = module![make_subcontext::<Handler>(requests).local::<Request>()];
    let report = Injector::new().verify(&broken, Roots::of::<Subcontext<Handler>>());
    let missing: Vec<String> = report
        .failures
        .iter()
        .map(|f| f.issue.key.to_string())
        .collect();
    assert_eq!(missing, ["Database"]);
}

// ---- partial activations ----

fn partial_activations() {
    let injector = Injector::new();
    let sole = module![binding("prod", Repo::Prod)];
    let plan = injector
        .plan(&sole, (), Roots::of::<Chosen>())
        .expect("the sole binding is selected");
    assert_eq!(plan.undetermined().len(), 1);
    assert_eq!(outcome(&sole, Repo::Dummy), "missing binding");

    let decided = injector
        .plan(&sole, Repo::Prod, Roots::of::<Chosen>())
        .expect("plans");
    assert!(decided.undetermined().is_empty());
}

/// A weak reference to a target whose only binding is undetermined: completing the activation
/// can take the target away, and with it the member.
fn partial_activations_and_weak_references() {
    let parent = parent_with(module![make::<AdminApi>().from(|| AdminApi)]);
    let module = module![
        make::<Health>().from(|| Health),
        make::<AdminApi>().tagged(Repo::Prod).from(|| AdminApi),
        many::<dyn Route>()
            .add_ref::<Health, _>()
            .weak::<AdminApi, _>(),
        make::<Http>().from(|routes: Arc<Set<dyn Route>>| Http { routes }),
    ];
    let injector = Injector::inherit(&parent);
    let both = |http: &Http, _: &AdminApi| paths(http);
    assert_eq!(
        injector.run(&module, (), both).expect("plans"),
        ["/health", "/admin"]
    );
    assert_eq!(
        injector.run(&module, Repo::Prod, both).expect("plans"),
        ["/health", "/admin"]
    );
    assert_eq!(
        injector.run(&module, Repo::Dummy, both).expect("plans"),
        ["/health"]
    );
}

// ---- verification ----

struct Payments;
struct Shop;

impl Database {
    fn embedded() -> Database {
        Database
    }

    fn connect() -> Database {
        Database
    }

    fn in_memory() -> Database {
        Database
    }
}

impl Payments {
    fn real() -> Payments {
        Payments
    }

    fn fake() -> Payments {
        Payments
    }
}

impl Shop {
    fn new(_: &Database, _: &Payments) -> Shop {
        Shop
    }
}

fn shop() -> Module {
    module![
        make::<Database>().from(Database::embedded),
        make::<Database>()
            .tagged(Repo::Prod)
            .from(Database::connect),
        make::<Database>()
            .tagged(Repo::Dummy)
            .from(Database::in_memory),
        make::<Payments>().tagged(World::Real).from(Payments::real),
        make::<Shop>().from(Shop::new),
    ]
}

fn verification() {
    let injector = Injector::new();
    let report = injector.verify(&shop(), Roots::of::<Shop>());
    assert_eq!((report.failures.len(), report.unused.len()), (1, 1));
    println!("{report}");

    let fixed = module![
        shop(),
        make::<Payments>().tagged(World::Mock).from(Payments::fake)
    ];
    let options = Verify::new()
        .exclude((Repo::Dummy, World::Real))
        .allow_unused();
    let report = injector.verify_with(&fixed, Roots::of::<Shop>(), &options);
    assert!(report.ok() && report.unused.len() == 1);

    // a binding whose tags the exclusions forbid is not reported as unused
    let report = injector.verify_with(
        &fixed,
        Roots::of::<Shop>(),
        &Verify::new().exclude(Repo::Dummy),
    );
    assert_eq!(report.unused.len(), 1);
    assert_eq!(
        report.unused[0].implementation(),
        Some("Database::embedded")
    );

    // a weak element is optional: it is never listed as unused
    let report = injector.verify(&http(), Roots::of::<Http>());
    assert!(report.ok(), "{report}");
}

// ---- binding identity ----

fn the_default() -> Chosen {
    Chosen("default")
}

fn always() -> Check {
    Check("always")
}

fn identity() {
    // one function written twice is one binding, so nothing conflicts
    let twice = module![
        make::<Chosen>().from(the_default),
        make::<Chosen>().from(the_default)
    ];
    assert_eq!(twice.bindings().len(), 1);
    assert_eq!(outcome(&twice, ()), "default");

    // a function pointer, like a closure that captures and a value, is identified by its instance
    let pointer: fn() -> Chosen = the_default;
    let pointers = module![
        make::<Chosen>().from(pointer),
        make::<Chosen>().from(pointer)
    ];
    assert_eq!(outcome(&pointers, ()), "conflicting bindings");

    // one implementation with the same tags is one element; with other tags, another element
    let elements = module![
        many::<Check>().add(always).add(always),
        many::<Check>().add(always).tagged(Repo::Prod),
    ];
    assert_eq!(members(&elements, Repo::Dummy), Ok(vec!["always"]));
    assert_eq!(members(&elements, Repo::Prod), Ok(vec!["always", "always"]));
}

fn main() {
    selection();
    sets();
    modifications();
    reachability();
    weak_references();
    unbound_keys();
    subcontexts();
    partial_activations();
    partial_activations_and_weak_references();
    verification();
    identity();
}
