//! The fragments that `README.md` quotes, compiled and run.
//!
//! Every function here holds the code of one section of the README; `main` calls them and checks
//! what they return. It prints the plan of the section "Planning, running, verifying", which the
//! README quotes, and nothing else.
//!
//! Run it with `cargo run --example tour`.

use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Duration;

use drist::{
    AsyncLifecycle, Axis, Component, DIKey, Error, Fiber, Functoid, Injector, Module,
    ProvisioningFailure, Roots, Set, StepKind, StopToken, Subcontext, Verify, fork, make,
    make_subcontext, many, modify, module,
};

// ---- the application the fragments are about ----

#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

#[derive(Clone, Copy, Axis)]
enum World {
    Real,
    Mock,
}

struct Config {
    dsn: String,
}

#[drist::interface]
trait Repository: Send + Sync {
    fn describe(&self) -> String;
}

struct Postgres {
    dsn: String,
}

impl Postgres {
    fn connect(config: &Config) -> Postgres {
        Postgres {
            dsn: config.dsn.clone(),
        }
    }
}

impl Repository for Postgres {
    fn describe(&self) -> String {
        format!("postgres at {}", self.dsn)
    }
}

struct InMemory;

impl Repository for InMemory {
    fn describe(&self) -> String {
        "memory".to_string()
    }
}

struct Pool {
    dsn: String,
}

impl Pool {
    fn open(config: &Config) -> Result<Pool, std::io::Error> {
        Ok(Pool {
            dsn: config.dsn.clone(),
        })
    }

    fn open_replica(config: &Config) -> Pool {
        Pool {
            dsn: format!("{}-replica", config.dsn),
        }
    }

    fn close(&self) {}
}

fn config() -> Config {
    Config {
        dsn: "db.internal/shop".to_string(),
    }
}

// ---- Definitions ----

#[rustfmt::skip]
fn definitions(config: Config) -> Module {
    module![
        make::<Config>().from_value(config),                            // a value
        make::<Postgres>().from(Postgres::connect),                     // a constructor
        make::<Pool>().from_resource(Pool::open, Pool::close),          // what it acquires, and its release
        make::<Pool>().named("replica").from(Pool::open_replica),       // a second component of one type
        make::<dyn Repository>().using::<Postgres, _>(),                // the component of another key
        make::<dyn Repository>().tagged(Repo::Dummy).from(|| InMemory), // only under a choice
    ]
}

fn check_definitions() -> Result<(), Error> {
    let app = definitions(config());
    let injector = Injector::new();
    let describe = |repository: &dyn Repository| repository.describe();
    assert_eq!(
        injector.run(&app, Repo::Prod, describe)?,
        "postgres at db.internal/shop"
    );
    assert_eq!(injector.run(&app, Repo::Dummy, describe)?, "memory");
    let pool = injector.run(&app, (), |pool: Arc<Pool>| pool.dsn.clone());
    assert_eq!(pool?, "db.internal/shop");
    let plan = injector.plan(&app, (), Roots::named::<Pool>("replica"))?;
    assert_eq!(plan.steps().len(), 2);
    Ok(())
}

// ---- Sets and modifications ----

#[drist::interface]
trait HealthCheck: Send + Sync {
    fn name(&self) -> &'static str;
}

struct RepositoryCheck;
struct DataDirCheck;
struct PaymentsCheck;

impl HealthCheck for RepositoryCheck {
    fn name(&self) -> &'static str {
        "repository"
    }
}

impl HealthCheck for DataDirCheck {
    fn name(&self) -> &'static str {
        "data dir"
    }
}

impl HealthCheck for PaymentsCheck {
    fn name(&self) -> &'static str {
        "payments"
    }
}

#[derive(Clone)]
struct Logger {
    fields: Vec<(String, String)>,
}

impl Logger {
    fn with(&self, key: &str, value: &str) -> Logger {
        let mut fields = self.fields.clone();
        fields.push((key.to_string(), value.to_string()));
        Logger { fields }
    }
}

#[rustfmt::skip]
fn health() -> Module {
    module![
        many::<dyn HealthCheck>()
            .add(|| RepositoryCheck)
            .add(|| DataDirCheck).tagged(Repo::Prod)
            .add(|| PaymentsCheck).tagged(World::Real),

        modify::<Logger>().by(|logger: &Logger| logger.with("app", "shop")),
    ]
}

fn check_health() -> Result<(), Error> {
    let app = module![
        health(),
        make::<Logger>().from(|| Logger { fields: Vec::new() })
    ];
    let names = |checks: &Set<dyn HealthCheck>| -> Vec<&'static str> {
        checks.iter().map(|check| check.name()).collect()
    };
    let injector = Injector::new();
    assert_eq!(
        injector.run(&app, (Repo::Prod, World::Mock), names)?,
        ["repository", "data dir"]
    );
    assert_eq!(
        injector.run(&app, (Repo::Dummy, World::Real), names)?,
        ["repository", "payments"]
    );
    let fields = injector.run(&app, (), |logger: &Logger| logger.fields.clone())?;
    assert_eq!(fields, [("app".to_string(), "shop".to_string())]);
    Ok(())
}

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

fn routes() -> Module {
    module![
        make::<Health>().from(|| Health),
        make::<AdminApi>().from(|| AdminApi),
        many::<dyn Route>()
            .add_ref::<Health, _>()
            .weak::<AdminApi, _>(),
    ]
}

fn check_routes() -> Result<(), Error> {
    let paths = |routes: &Set<dyn Route>| -> Vec<&'static str> {
        routes.iter().map(|route| route.path()).collect()
    };
    let injector = Injector::new();
    assert_eq!(injector.run(&routes(), (), paths)?, ["/health"]);
    let both = injector.run(&routes(), (), |routes: &Set<dyn Route>, _: &AdminApi| {
        paths(routes)
    })?;
    assert_eq!(both, ["/health", "/admin"]);
    Ok(())
}

// ---- Named dependencies ----

struct Replication {
    from: String,
    to: String,
}

impl Replication {
    fn new(primary: &Pool, replica: &Pool) -> Replication {
        Replication {
            from: primary.dsn.clone(),
            to: replica.dsn.clone(),
        }
    }
}

fn replication() -> Module {
    module![
        make::<Replication>()
            .from(Replication::new)
            .annotate_arg(0, "primary")
            .annotate_arg(1, "replica"),
    ]
}

#[derive(Component)]
struct Databases {
    #[id("primary")]
    primary: Arc<Pool>,
    #[id("replica")]
    replica: Arc<Pool>,
}

fn databases() -> Module {
    module![make::<Databases>()]
}

fn check_named() -> Result<(), Error> {
    let pools = module![
        make::<Config>().from_value(config()),
        make::<Pool>().named("primary").from(Pool::open),
        make::<Pool>().named("replica").from(Pool::open_replica),
    ];
    let app = module![pools, replication(), databases()];
    let injector = Injector::new();
    let replication = injector.run(&app, (), |r: &Replication| (r.from.clone(), r.to.clone()))?;
    assert_eq!(replication.1, "db.internal/shop-replica");
    let databases = injector.run(&app, (), |d: &Databases| {
        (d.primary.dsn.clone(), d.replica.dsn.clone())
    })?;
    assert_eq!(replication, databases);
    Ok(())
}

// ---- Functoids ----

struct Banner {
    text: String,
}

fn check_summary() -> Result<(), Error> {
    let length = Functoid::of(|banner: &Banner| banner.text.len());
    let title = Functoid::<Arc<String>>::identity().annotate_arg(0, "title");
    let summary = length.map2(title, |n, title| format!("{n} characters for the {title}"));
    // summary depends on Banner and on the String named "title"

    assert_eq!(
        summary.dependencies(),
        [DIKey::of::<Banner>(), DIKey::named::<String>("title")]
    );
    let app = module![
        make::<Banner>().from(|| Banner {
            text: "Hello".to_string()
        }),
        make::<String>()
            .named("title")
            .from_value("page".to_string()),
        make::<String>().named("summary").from(summary),
    ];
    let text = Injector::new().run(
        &app,
        (),
        Functoid::<Arc<String>>::identity().annotate_arg(0, "summary"),
    )?;
    assert_eq!(*text, "5 characters for the page");
    Ok(())
}

// ---- Background workers ----

struct Index {
    refreshed: AtomicUsize,
}

impl Index {
    fn refresh_until(&self, stop: StopToken) {
        while !stop.wait_timeout(Duration::from_millis(1)) {
            self.refreshed.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn workers() -> Module {
    module![
        make::<Index>().from(|| Index {
            refreshed: AtomicUsize::new(0)
        }),
        make::<Fiber>().from(|index: Arc<Index>| fork(move |stop| index.refresh_until(stop))),
    ]
}

fn check_workers() -> Result<(), Error> {
    let injector = Injector::new();
    let plan = injector.plan(&workers(), (), Roots::of::<Fiber>())?;
    let locator = injector.produce(&plan)?;
    let worker = locator.get::<Fiber>()?;
    assert!(!worker.is_done());
    locator.close()?;
    assert!(worker.is_done());
    assert!(worker.wait().is_ok());
    Ok(())
}

// ---- Asynchronous construction ----

struct Client {
    url: String,
}

async fn connect(config: Arc<Config>) -> Result<Client, std::io::Error> {
    Ok(Client {
        url: format!("https://{}", config.dsn),
    })
}

struct Session {
    client: Arc<Client>,
}

fn clients(log: Journal) -> Module {
    module![
        make::<Client>().from(connect),
        make::<Session>().from(move |client: Arc<Client>| {
            let log = log.clone();
            AsyncLifecycle::new(Session { client }, move || async move {
                log.write("session closed");
            })
        }),
    ]
}

async fn use_session(injector: &Injector, app: &Module) -> Result<String, Error> {
    let url = injector
        .run_async(app, (), |session: Arc<Session>| async move {
            session.client.url.clone()
        })
        .await?;
    Ok(url)
}

fn check_async() -> Result<(), Error> {
    let log = Journal::default();
    let app = module![make::<Config>().from_value(config()), clients(log.clone())];
    let injector = Injector::new();
    let url = block_on(use_session(&injector, &app))?;
    assert_eq!(url, "https://db.internal/shop");
    assert_eq!(log.take(), ["session closed"]);

    let plan = injector.plan(&app, (), Roots::of::<Session>())?;
    assert!(plan.is_async());
    let refused = injector.produce(&plan).expect_err("an asynchronous plan");
    assert!(matches!(
        refused.failure,
        ProvisioningFailure::Asynchronous { .. }
    ));
    Ok(())
}

/// Runs a future on this thread, sleeping while it waits: any executor would do.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

// ---- Subcontexts ----

struct Request {
    path: String,
}

struct Orders {
    table: String,
}

struct OrderHandler {
    answer: String,
}

impl OrderHandler {
    fn new(request: &Request, orders: &Orders) -> OrderHandler {
        OrderHandler {
            answer: format!("{} from {}", request.path, orders.table),
        }
    }
}

// what is bound here is made for every request
fn requests() -> Module {
    module![make::<OrderHandler>().from(OrderHandler::new)]
}

fn application() -> Module {
    module![
        make::<Orders>().from(|| Orders {
            table: "orders".to_string()
        }),
        make_subcontext::<OrderHandler>(requests()).local::<Request>(),
        make::<Server>().from(|handlers: Arc<Subcontext<OrderHandler>>| Server { handlers }),
    ]
}

struct Server {
    handlers: Arc<Subcontext<OrderHandler>>,
}

impl Server {
    fn handle(&self, path: &str) -> Result<String, Error> {
        let request = Request {
            path: path.to_string(),
        };
        self.handlers
            .provide(request)
            .run(|handler| handler.answer.clone())
    }
}

fn check_subcontext() -> Result<(), Error> {
    let answer = Injector::new().run(&application(), (), |server: &Server| {
        server.handle("/orders/7")
    })??;
    assert_eq!(answer, "/orders/7 from orders");
    Ok(())
}

// ---- Factories ----

struct Greeter {
    greeting: String,
}

struct Letter {
    text: String,
}

impl Letter {
    fn new(greeter: &Greeter, recipient: String) -> Letter {
        Letter {
            text: format!("{}, {recipient}!", greeter.greeting),
        }
    }
}

type LetterWriter = dyn Fn(String) -> Letter + Send + Sync;

fn letters() -> Module {
    module![
        make::<Greeter>().from(|| Greeter {
            greeting: "Hello".to_string()
        }),
        make::<LetterWriter>().from_factory(Letter::new),
    ]
}

fn check_letters() -> Result<(), Error> {
    let texts = Injector::new().run(&letters(), (), |write: Arc<LetterWriter>| {
        [write("Ada".to_string()).text, write("Bob".to_string()).text]
    })?;
    assert_eq!(texts, ["Hello, Ada!", "Hello, Bob!"]);
    Ok(())
}

// ---- Replacing bindings in tests ----

struct FakeRepository;

impl Repository for FakeRepository {
    fn describe(&self) -> String {
        "fake".to_string()
    }
}

fn check_for_test() -> Result<(), Error> {
    let app = definitions(config());
    let for_test = app.overridden_by(module![make::<dyn Repository>().from(|| FakeRepository)]);

    let describe = |repository: &dyn Repository| repository.describe();
    for repo in [Repo::Prod, Repo::Dummy] {
        assert_eq!(Injector::new().run(&for_test, repo, describe)?, "fake");
    }
    Ok(())
}

// ---- Planning, running, verifying ----

fn plan_produce_run() -> Result<(), Error> {
    let app = definitions(config());

    let injector = Injector::new();
    let plan = injector.plan(&app, Repo::Prod, Roots::of::<dyn Repository>())?;
    println!("{plan}"); // the steps, in order, with the positions of the definitions
    let dot = plan.to_dot(); // the same as a Graphviz graph

    let locator = injector.produce(&plan)?;
    let repository: Arc<dyn Repository> = locator.get::<dyn Repository>()?;
    locator.close()?;

    // or all of it at once
    let described = injector.run(&app, Repo::Prod, |r: &dyn Repository| r.describe())?;

    assert!(dot.starts_with("digraph plan {"));
    assert_eq!(repository.describe(), described);
    assert_eq!(plan.steps()[0].kind(), StepKind::Make);
    Ok(())
}

#[rustfmt::skip]
fn verification() -> Result<(), Error> {
    let app = module![definitions(config()), health()];
    let injector = Injector::new();
    let report = injector.verify_with(
        &app,
        Roots::of::<dyn Repository>().and::<Set<dyn HealthCheck>>(),
        &Verify::new()
            .exclude((Repo::Dummy, World::Real)) // a combination that is not supported
            .provided::<Logger>(),               // comes from outside
    );
    report.into_result()?;
    Ok(())
}

// ---- helpers ----

/// A record of events, shared by the closures that write it.
#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Vec<String>>>);

impl Journal {
    fn write(&self, event: &str) {
        self.0
            .lock()
            .expect("no writer panics")
            .push(event.to_string());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("no writer panics"))
    }
}

fn main() -> Result<(), Error> {
    check_definitions()?;
    check_health()?;
    check_routes()?;
    check_named()?;
    check_summary()?;
    check_workers()?;
    check_async()?;
    check_subcontext()?;
    check_letters()?;
    check_for_test()?;
    plan_produce_run()?;
    verification()?;
    Ok(())
}
