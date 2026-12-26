# drist: distage for Rust

A dependency injection library in which one module describes every way to assemble an
application, and all of them can be checked before anything is constructed. It is a Rust port of
the core of [distage](https://izumi.7mind.io/distage/), the dependency injection library of the
Scala project [Izumi](https://github.com/7mind/izumi), and of its role launcher, which makes one
program of several entrypoints and lets every launch choose among them. It follows the Go port,
Gore: the same rules, held to the same recorded answers of Scala distage, behind a surface in
which ordinary functions and closures are constructors and the compiler checks every binding.

Constructors can be synchronous or `async`; one engine runs both, and the asynchronous form needs
no particular runtime.

**Status:** new and unreleased. The API can still change, there are no tagged versions and the
crate is not published. It needs Rust 1.85 or later (edition 2024) and contains no `unsafe` code.
Without its default features it has no dependencies.

## The idea in one file

An application is mostly the same in production and in tests; a few parts differ. Here the
repository is either Postgres or an in-memory fake. Both variants are in one module, and the module
is checked as a whole. This is [`examples/quickstart.rs`](examples/quickstart.rs):

```rust
//! The idea of distage in one file: an application that can be assembled in two ways, a check of
//! both, and a run of each.
//!
//! Run it with `cargo run --example quickstart`.

use std::sync::Arc;

use drist::{Axis, Injector, Module, Roots, make, module};

// The application. Apart from one attribute, its types and constructors do not refer to the
// library.

#[drist::interface]
trait Repository: Send + Sync {
    fn describe(&self) -> String;
}

struct Postgres {
    dsn: String,
}

struct InMemory;

impl Repository for Postgres {
    fn describe(&self) -> String {
        format!("postgres at {}", self.dsn)
    }
}

impl Repository for InMemory {
    fn describe(&self) -> String {
        "memory".to_string()
    }
}

struct Config {
    dsn: String,
}

impl Postgres {
    fn connect(config: &Config) -> Postgres {
        println!("connect to {}", config.dsn);
        Postgres {
            dsn: config.dsn.clone(),
        }
    }

    fn disconnect(&self) {
        println!("disconnect from {}", self.dsn);
    }
}

struct Service {
    repository: Arc<dyn Repository>,
}

impl Service {
    fn new(repository: Arc<dyn Repository>) -> Service {
        Service { repository }
    }

    fn serve(&self) {
        println!("serving from {}", self.repository.describe());
    }
}

// The ways to assemble it: one axis with two choices, and a binding of the repository for each.

#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

fn app() -> Module {
    module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from_resource(Postgres::connect, Postgres::disconnect),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(|| InMemory),
        make::<Service>().from(Service::new),
    ]
}

fn main() -> Result<(), drist::Error> {
    let injector = Injector::new();

    // app() has a mistake that shows only in production: nothing binds Config. Verification
    // finds it without connecting to anything.
    println!("{}", injector.verify(&app(), Roots::of::<Service>()));

    let config = Config {
        dsn: "db.internal/shop".to_string(),
    };
    let fixed = module![app(), make::<Config>().from_value(config)];
    println!("{}", injector.verify(&fixed, Roots::of::<Service>()));

    // run plans what the function needs, constructs it, calls the function and releases
    // everything. The in-memory assembly never touches Config or Postgres.
    for repo in [Repo::Dummy, Repo::Prod] {
        injector.run(&fixed, repo, |service: &Service| service.serve())?;
    }
    Ok(())
}
```

`cargo run --example quickstart` prints:

```text
verification failed: 1 failure, 0 unused bindings

missing binding: Config
    path: Service -> dyn Repository -> Config
    needed by:
        make dyn Repository {repo:prod} := Postgres::connect(&Config) (examples/quickstart.rs:77)
    under: repo:prod
    counterexample: repo:prod
verification passed: every permitted activation gives a plan (5 pairs of a key and a partial activation examined)
serving from memory
connect to db.internal/shop
serving from postgres at db.internal/shop
disconnect from db.internal/shop
```

What happened:

- `verify` found that the production variant cannot be assembled. It names the missing component,
  the chain of dependencies that leads to it, the binding that needs it and an activation that
  reproduces the failure. `Postgres::connect` was not called to find this out.
- `run` with `repo:dummy` constructed two components. `Config` and `Postgres` are not part of that
  plan, so they were neither constructed nor required.
- `run` with `repo:prod` connected, served and disconnected: what a constructor acquires is
  released when the run ends, in reverse order of acquisition.
- The one line that refers to the library in the application's own types is
  `#[drist::interface]`: it lets any implementation of `Repository` be bound to the key
  `dyn Repository`, and lets a constructor borrow it as `&dyn Repository`.

## Install

The crate is not published on crates.io and the repository has no public address yet. Depend on
a checkout by path, or on the repository by git once it has an address:

```toml
[dependencies]
drist = { path = "../drist" }
```

| Feature | Default | What it adds |
| --- | --- | --- |
| `macros` | yes | `#[drist::interface]`, `#[derive(Axis)]`, `#[derive(Component)]` (the crate `drist-macros`, with `syn` and `quote`) |
| `signals` | yes | `drist::roles::main` handles SIGINT, SIGTERM and SIGHUP (the crate `ctrlc`) |

With `default-features = false` the crate has no dependencies; an axis and an interface are then
implemented by hand (the traits `Axis` and `Interface`).

## Concepts

| Concept | Meaning | In code |
| --- | --- | --- |
| Component | What is injected: a shared `Arc<T>`, `T: Send + Sync + 'static`; `T` may be `dyn Trait` | `&T` or `Arc<T>` as a parameter |
| Key | A component: its type and, optionally, a name | `DIKey::of::<T>()`, `DIKey::named::<T>("name")` |
| Functoid | A function together with the list of what it needs | any function or closure; `Functoid::of`, `map`, `map2`, `zip` |
| Binding | How the component of a key is made, and under which choices | `make`, `many`, `modify`, `make_subcontext` |
| Module | An immutable collection of bindings | `module![...]`, `overridden_by` |
| Axis | A dimension in which assemblies differ, with a closed list of choices | `#[derive(Axis)] enum Repo { Prod, Dummy }` |
| Activation | A choice on some or all axes | `Repo::Prod`, `(Repo::Prod, World::Mock)`, `Activation::of(...)` |
| Plan | Which bindings make the roots, and in which order | `Injector::plan` |
| Locator | The components that executing a plan produced | `Injector::produce`, `get`, `close` |
| Report | Whether every activation gives a plan | `Injector::verify` |

A plan is computed from declarations alone. A functoid has no way to ask for a component while it
runs, so everything a constructor needs is known before it is called. That is what makes it
possible to plan, to leave out what the roots do not need, and to verify.

## Definitions

```rust
make::<Config>().from_value(config),                            // a value
make::<Postgres>().from(Postgres::connect),                     // a constructor
make::<Pool>().from_resource(Pool::open, Pool::close),          // what it acquires, and its release
make::<Pool>().named("replica").from(Pool::open_replica),       // a second component of one type
make::<dyn Repository>().using::<Postgres, _>(),                // the component of another key
make::<dyn Repository>().tagged(Repo::Dummy).from(|| InMemory), // only under a choice
```

These lines are the body of a `module![...]`; the last two bind `dyn Repository` to the
`Postgres` component by default and to an in-memory one under `repo:dummy`.

A constructor is a function or a closure of up to 16 parameters. A parameter is `&T`, which
borrows the component of the key `T` for the call, or `Arc<T>`, which receives a shared handle to
keep. Nothing is taken by value: a component is shared by everything that depends on it, and a
constructor that wants a copy takes `&T` and clones. A constructor returns the value, an `Arc` or a
`Box` of it, a `Lifecycle` or an `AsyncLifecycle`, a `Result` of one of these, or a future of one
of these. When `Arc<T>` implements a marked trait wherever `T` does (a forwarding implementation), a
constructor of the trait object that returns an `Arc` is ambiguous and the compiler asks for a
type: it returns the implementation by value, or `Shared(arc)` for an `Arc` that exists already.

The key of a trait object, `make::<dyn Repository>()`, accepts any implementation of a trait that
is marked with `#[drist::interface]`, and a constructor can then take `&dyn Repository`. The mark
is needed because stable Rust cannot say "implements" generically. A trait that cannot be marked,
such as a trait of another crate, works when the constructor returns `Arc<dyn Trait>` or
`Box<dyn Trait>` and the components that use it take `Arc<dyn Trait>`.

The compiler checks what it can: a constructor of the wrong shape, a result that does not fit the
key, a release function of the wrong shape, a set element of another type. The message names
what was expected; for a closure that takes `Config` by value it begins:

```text
error[E0277]: `{closure@src/main.rs:6:78: 6:89}` is not a constructor
    = note: a constructor is a function or a closure of up to 16 parameters, each `&T` or `Arc<T>`, that is `Send + Sync + 'static`; annotate the parameter types of a closure
```

The rest does not panic: it is kept with the position of the definition and returned by
`Module::validate`, by planning and by verification. That is a parameter position or type that a
functoid does not have, an empty name for a dependency, two choices of one axis on a binding, a
key bound both as a set and as a single component, a modification of a set, and an axis that is
declared wrongly.

### Which binding is selected

The bindings of a key whose tags contradict the activation are dropped. Then:

- if one binding is left, it is selected;
- if several are left, the one whose tags include the tags of all the others is selected, provided
  the activation satisfies it. So an untagged binding is a default, and a more specific binding
  overrides a less specific one;
- if several are left and none is such, they conflict and planning fails;
- if none is left, the key is missing and planning fails.

Counting tags is not the rule, and neither is "filter, then expect one". The full rule, with the
cases that upstream tests use and the meaning of an activation that leaves an axis open, is in
[docs/activation-semantics.md](docs/activation-semantics.md).

An axis is an enumeration of unit variants. Its name and the names of its choices are the
identifiers in kebab case (`Repo::Dummy` is `repo:dummy`), and its identity is its Rust type.

### Sets and modifications

The elements of a set are bound one by one, each under its own condition; the component is a
`Set<T>`, which reads as a slice of `Arc<T>`. A modification transforms a component after it was
made, wherever it was bound.

```rust
many::<dyn HealthCheck>()
    .add(|| RepositoryCheck)
    .add(|| DataDirCheck).tagged(Repo::Prod)
    .add(|| PaymentsCheck).tagged(World::Real),

modify::<Logger>().by(|logger: &Logger| logger.with("app", "shop")),
```

`add_ref` adds a component by key and makes the set depend on it. `weak` adds the same instance
only if another path from the roots already needs it. For example, an HTTP server can take
`&Set<dyn Route>` without starting the admin API unless something else also needs `AdminApi`:

```rust
many::<dyn Route>()
    .add_ref::<Health, _>()
    .weak::<AdminApi, _>(),
```

A weak target must be bound in the same module. A component of a parent locator or a local
dependency of a subcontext does not count. A retained element takes part in the order of
construction and in the search for cycles.

### Background workers

`fork` makes a thread a resource. A constructor that receives the dependencies of the worker
returns what `fork` returns, a `Lifecycle<Fiber>` (inside an `io::Result`, for when the thread
cannot be started). Here `refresh_until` takes the `StopToken` of the worker:

```rust
make::<Fiber>().from(|index: Arc<Index>| fork(move |stop| index.refresh_until(stop))),
```

```rust
fn refresh_until(&self, stop: StopToken) {
    while !stop.wait_timeout(Duration::from_millis(1)) {
        self.refreshed.fetch_add(1, Ordering::SeqCst);
    }
}
```

Only a plan that needs the `Fiber` starts it. Every locator starts a worker of its own, when the
component is constructed; construction does not wait for the worker to be ready. A worker that
ends does not stop the application: `is_done`, `wait`, `wait_timeout` and the future `finished`
observe it, and `cancel` asks it to stop.

Closing the locator asks the worker to stop and waits for its thread to end **before releasing
its dependencies**. The worker must look at its `StopToken`; the release waits however long that
takes. The release reports how the worker ended: an error it returned or its panic, as a
`FiberError`. An asynchronous task belongs to the runtime of the application: a constructor
spawns it there and returns an `AsyncLifecycle` whose release stops it and awaits its end.

### Named dependencies

The parameters of a Rust function have names that a library cannot read. A named dependency is
declared on the binding, by position:

```rust
make::<Replication>()
    .from(Replication::new)
    .annotate_arg(0, "primary")
    .annotate_arg(1, "replica"),
```

or the component is a struct that derives `Component`, which is built from its fields; `#[id]`
names the component a field receives:

```rust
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
```

A field written `Arc<T>` receives the component of `T`, a field of another type `T` a clone of it,
and a field marked `#[default]` is filled with `Default::default()`. The derive sees how a type is
written: an alias of `Arc` under another name is an ordinary type to it. `annotate_type::<T>(name)`
names the only unnamed parameter of type `T`, and refuses a type that several parameters have.

### Functoids

Definitions accept functions and closures directly; a `Functoid` is named only where one is
composed. A composition declares everything its parts need:

```rust
let length = Functoid::of(|banner: &Banner| banner.text.len());
let title = Functoid::<Arc<String>>::identity().annotate_arg(0, "title");
let summary = length.map2(title, |n, title| format!("{n} characters for the {title}"));
// summary depends on Banner and on the String named "title"
```

The combinators are `of`, `pure`, `identity`, `map`, `map2`, `zip`, `add_dependency` (with
`_named` and `_key`), `annotate_arg` and `annotate_type`. There is no `flat_map`: what a
computation needs must not depend on a value that exists only when it runs.

### Resources

The destructor of a component is its first release: a locator lets go of its components in the
reverse order of construction, and a component that nothing else holds is dropped then. Two forms
add a release that the destructor does not do. `from_resource` takes the constructor and a
function that receives what it made; a constructor that returns a `Lifecycle` gives the value and
its release together. From [`examples/readme_resources.rs`](examples/readme_resources.rs):

```rust
fn register(pool: &Pool) -> Lifecycle<Registration> {
    println!("register with {}", pool.dsn);
    Lifecycle::new(
        Registration {
            name: "shop".to_string(),
        },
        || println!("deregister"),
    )
}
```

```rust
fn app() -> Module {
    module![
        make::<Config>().from_value(Config {
            dsn: "db.internal/shop".to_string(),
        }),
        make::<Connection>().from(|| Connection),
        make::<Pool>().from_resource(Pool::open, Pool::close),
        make::<Registration>().from(register),
    ]
}
```

`Connection` prints when it is dropped, and `Pool::open` takes it as `&Connection`. The program
runs the module once as it is and once with a `Registration` whose constructor returns an error.
`cargo run --example readme_resources` prints:

```text
open the pool db.internal/shop
register with db.internal/shop
serve as shop
deregister
close the pool db.internal/shop
drop the connection
Ok(())
open the pool db.internal/shop
register with db.internal/shop
close the pool db.internal/shop
drop the connection
cannot make Registration with readme_resources::refuse(&Pool) (examples/readme_resources.rs:89): the registry refused
```

For each component the release runs before the locator lets go of the component, in the reverse
order of construction. A component that someone else still holds lives on, but its release ran
all the same. A constructor that fails releases what was acquired before it, and the error names
the key, the binding and the cause.

`Locator::close` consumes the locator and returns the releases that failed; every release runs,
whatever the others return, and a release that panics is one that failed. Dropping a locator
without closing it releases in the same way and discards the failures.

### Asynchronous construction

An `async` constructor, a constructor that returns a future, an `AsyncLifecycle` and a release
function that returns a future make a binding asynchronous. A plan that has such a binding is
executed with `produce_async` or `run_async`, and its locator closed with `close_async`. These are
futures that need no particular runtime; the synchronous `produce` and `run` refuse such a plan
before anything runs.

```rust
async fn connect(config: Arc<Config>) -> Result<Client, std::io::Error> {
    Ok(Client {
        url: format!("https://{}", config.dsn),
    })
}
```

```rust
let url = injector
    .run_async(app, (), |session: Arc<Session>| async move {
        session.client.url.clone()
    })
    .await?;
```

The future of an asynchronous constructor must not keep a borrow of a parameter, because it has to
be `'static`: an `async fn` or an `async` block that uses a parameter takes it as `Arc<T>`, and a
function that reads `&T` and returns a future that does not borrow from it is accepted. The steps
still run one after another, never at the same time. Dropping the future of `produce_async` or
`run_async` before it is ready releases what was acquired so far as dropping a locator does:
synchronous releases run, asynchronous ones do not.

The futures are `Send`, so they run wherever the application spawns them.
[`examples/with_tokio.rs`](examples/with_tokio.rs) does all of the above on the multi-threaded
runtime of tokio: a repository that is connected and closed asynchronously, four requests served
from four spawned tasks through a subcontext, the synchronous assembly beside it, and a launch of
two asynchronous roles. `cargo run --example with_tokio` prints:

```text
connected to db.internal/shop
disconnected from db.internal/shop
request 1 answered from postgres at db.internal/shop
request 2 answered from postgres at db.internal/shop
request 3 answered from postgres at db.internal/shop
request 4 answered from postgres at db.internal/shop
synchronously: memory
connected to db.internal/shop
migrated postgres at db.internal/shop to version 42
api serves from postgres at db.internal/shop
api stopped
disconnected from db.internal/shop
```

### Subcontexts

A subcontext makes its component anew for every run, from a module of its own and from values the
caller passes, and releases it when the run ends. A typical use is one request:

```rust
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
```

```rust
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
```

What the module of a subcontext does not bind comes from the application and is shared by all
runs: `Orders` above is made once. The module is planned and verified together with the
application, so a missing binding inside a subcontext is found before the first request. A run
with asynchronous steps, or with an asynchronous extracting function, is done with `run_async`;
`Subcontext::is_async` tells whether a run needs it.

### Factories

A factory is a function that makes a new value on every call. Some parameters of the constructor
come from the caller, the rest are injected once:

```rust
impl Letter {
    fn new(greeter: &Greeter, recipient: String) -> Letter {
        Letter {
            text: format!("{}, {recipient}!", greeter.greeting),
        }
    }
}

type LetterWriter = dyn Fn(String) -> Letter + Send + Sync;
```

```rust
make::<LetterWriter>().from_factory(Letter::new),
```

The function takes up to eight components first and then one to three arguments of the factory,
by value. What a factory makes belongs to its caller: the locator neither shares nor releases it.

### Replacing bindings in tests

```rust
let for_test = app.overridden_by(module![make::<dyn Repository>().from(|| FakeRepository)]);
```

An override replaces every binding of the key, whatever its tags. Elements of sets and
modifications accumulate. A set overridden by a single binding is a definition error.

A module holds a definition once. A function and a closure whose captures have no size (one that
captures nothing, for instance) have no state and are the same implementation wherever the module
is built, so a function that returns a module can be called from several places and the results
combined. A closure that captures something of non-zero size, a value given to `from_value` and a
function pointer are each the same only as that instance.

## Planning, running, verifying

```rust
let injector = Injector::new();
let plan = injector.plan(&app, Repo::Prod, Roots::of::<dyn Repository>())?;
println!("{plan}"); // the steps, in order, with the positions of the definitions
let dot = plan.to_dot(); // the same as a Graphviz graph

let locator = injector.produce(&plan)?;
let repository: Arc<dyn Repository> = locator.get::<dyn Repository>()?;
locator.close()?;

// or all of it at once
let described = injector.run(&app, Repo::Prod, |r: &dyn Repository| r.describe())?;
```

The plan names, for every step, the binding and where it was defined. In
[`examples/tour.rs`](examples/tour.rs) this is the only output, and `cargo run --example tour`
prints:

```text
plan for dyn Repository under the activation repo:prod
  make Config := value() (examples/tour.rs:103)
  make Postgres := Postgres::connect(&Config) (examples/tour.rs:104)
  make dyn Repository := ref(Postgres) (examples/tour.rs:107)
```

A plan can be produced any number of times; every execution has its own components.
`Injector::inherit(&locator)` plans and produces on top of an existing locator, whose locators
must then be closed before it.

Planning reports every failure it finds, not the first: missing bindings with the path from a
root, conflicts with the bindings concerned, conditions on an axis that the activation leaves open,
and dependency cycles.

```rust
let report = injector.verify_with(
    &app,
    Roots::of::<dyn Repository>().and::<Set<dyn HealthCheck>>(),
    &Verify::new()
        .exclude((Repo::Dummy, World::Real)) // a combination that is not supported
        .provided::<Logger>(),               // comes from outside
);
report.into_result()?;
```

`verify` decides whether planning the roots succeeds under every complete activation that is not
excluded. The answer is exact: it is the answer that planning under each of those activations
would give, computed without enumerating them. A report lists

- every distinct failure, as planning reports it, with the partial activation that causes it and a
  complete activation to reproduce it;
- bindings that could apply and are never selected. They fail verification unless
  `allow_unused` is given. Weak elements are optional and are not listed as unused;
- whether the work stopped at its `budget`. An incomplete report is not a success.

In a test, `Injector::new().verify(&app, roots).into_result()?` checks every assembly of an
application in one line.

## Roles

An application often has several entrypoints: a server, a migration, a one-off report. Module
`drist::roles` puts them into one program and lets every launch choose which of them to run, as
the role launcher of distage-framework does. A role is a component that is started from the
command line: a task does its work and ends, a service runs until the application is stopped.

This is [`examples/readme_roles.rs`](examples/readme_roles.rs), in parts. A component that both
roles use, with a release:

```rust
struct Database {
    name: String,
    out: Output,
}

fn connect(out: &Output) -> Result<Database, BoxError> {
    writeln!(&*out, "connect to postgres")?;
    Ok(Database {
        name: "postgres".to_string(),
        out: out.clone(),
    })
}

fn disconnect(db: &Database) -> std::io::Result<()> {
    writeln!(&db.out, "disconnect from {}", db.name)
}
```

A task, which reads its free arguments, and a service, which reads an option of its own. `Output`
is where roles print; the launcher provides it, writes it to the standard output and keeps its own
log on the standard error. A real server would run until a signal asks it to stop; this one
answers one request and then asks the application to stop through the `ShutdownInitiator`, so
that the example ends by itself:

```rust
impl Task for Migrate {
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        let version = args.free_args.join(" ");
        writeln!(&self.out, "migrate {} to version {version}", self.db)?;
        Ok(())
    }
}
```

```rust
impl Service for Api {
    fn start(&self, args: &EntrypointArgs) -> Result<Stop, BoxError> {
        let address = args
            .find_value(&self.listen)
            .map_or("localhost:8080", |v| v.value.as_str());
        writeln!(&self.out, "serve {} on {address}", self.db)?;
        let (db, out, shutdown) = (self.db.clone(), self.out.clone(), self.shutdown.clone());
        let server = std::thread::spawn(move || {
            let _ = writeln!(&out, "answer a request from {db}");
            shutdown.initiate();
        });
        let out = self.out.clone();
        Ok(Stop::new(move || -> Result<(), BoxError> {
            server.join().map_err(|_| "the server thread panicked")?;
            writeln!(&out, "stop serving")?;
            Ok(())
        }))
    }
}
```

The application: the roles declared next to the components they use, the database bound once per
choice of an axis, and the bundled roles:

```rust
#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

// The roles are declared next to the components they use.
fn shop() -> App {
    let mut api_options = ParserDef::new();
    let listen = api_options.arg(
        "listen",
        "l",
        "the address to listen on, localhost:8080 by default",
        "<host:port>",
    );
    App::new(
        "shop",
        module![
            make_task::<Migrate>(
                Descriptor::new("migrate")
                    .doc("bring the schema to a version")
                    .free_args()
            )
            .from(|db: &Database, out: &Output| Migrate {
                db: db.name.clone(),
                out: out.clone(),
            }),
            make_service::<Api>(
                Descriptor::new("api")
                    .doc("serve the API")
                    .options(&api_options)
            )
            .from(
                move |db: &Database, out: &Output, shutdown: &ShutdownInitiator| Api {
                    db: db.name.clone(),
                    out: out.clone(),
                    shutdown: shutdown.clone(),
                    listen: listen.clone(),
                }
            ),
            make::<Database>()
                .tagged(Repo::Prod)
                .from_resource(connect, disconnect),
            make::<Database>()
                .tagged(Repo::Dummy)
                .from(|out: &Output| Database {
                    name: "memory".to_string(),
                    out: out.clone(),
                }),
            bundled(), // :help, :all-tasks, :all-roles
        ],
    )
    .default_activation(Repo::Dummy)
}
```

Its `main` runs the two checks shown further down and then hands the process to the launcher:

```rust
fn main() {
    check_the_wiring();
    launch_in_a_test();
    drist::roles::main(shop())
}
```

With the default activation the database is the one in memory, and nothing of the API is
constructed: `cargo run --example readme_roles -- :migrate 42` prints:

```text
migrate memory to version 42
```

With the production database, both roles share one connection, and what was acquired is released
after the service stopped:
`cargo run --example readme_roles -- -u repo:prod :migrate 42 :api --listen=:8080` prints:

```text
connect to postgres
migrate postgres to version 42
serve postgres on :8080
answer a request from postgres
stop serving
disconnect from postgres
```

Tasks run before services whatever the order on the command line:
`cargo run --example readme_roles -- :api :migrate 7` prints:

```text
migrate memory to version 7
serve memory on localhost:8080
answer a request from memory
stop serving
```

- **One plan for the launch.** The roles named on the command line are the roots of one plan. The
  database above is connected once for both roles, and a launch of `:migrate` alone constructs
  nothing of the API.
- **Order.** Tasks run first, in the order of the command line; then the services start. On SIGINT,
  SIGTERM or SIGHUP, or when a component asks for it through `ShutdownInitiator`, the services are
  stopped in reverse and everything acquired is released. The same happens when a task or a
  service fails, and every failure is returned in a `LaunchError`.
- **Synchronous or not.** `App::run` is synchronous and refuses, before constructing anything, a
  launch that must be awaited; `App::run_async` also runs asynchronous roles and constructors and
  needs no particular runtime.
- **The command line.** Options of the application come first, then a section per role:
  `shop [options] :role [options] [-- free arguments] :role ...`. The launcher understands
  `-u axis:choice` (repeatable), `-ll level` and `-lf text|json` for its logger. An application
  declares further options with `App::options`, a role in its descriptor. An option that nobody
  declared is an error, as are free arguments for a role that takes none, an unknown role and an
  unknown choice.
- **Bundled roles.** `roles::bundled()` adds `:help`, which prints the options, the roles and the
  axes, and `:all-tasks` and `:all-roles`.
- **Checked in a test.** `App::check` verifies that every role can be assembled under every
  activation, without constructing anything. Its configuration can leave roles out
  (`"* -api -all-roles"`) and exclude combinations of choices that the application does not
  support (`"repo:dummy world:real"` forbids the two together).

```rust
let report = shop().check(&CheckConfig::new());
assert!(report.ok(), "{report}");
```

Module `drist::cli` is the parser of that command line. It parses 34,425 recorded command lines as
the parser of the Scala launcher does and renders the same help text. [docs/roles.md](docs/roles.md)
describes a launch step by step, what happens on every kind of failure, and the differences from
upstream and from Gore; the main ones are that roles come from the module instead of from scanned
plugins, that there are no configuration files, and that undeclared options are errors.

## What is guaranteed

- Planning and verification call no constructor and acquire nothing.
- Only what the roots need is planned and constructed. A missing dependency, a conflict or a cycle
  among bindings that nothing needs does not fail planning. Mistakes in the definitions themselves
  are reported for the whole module.
- Components are constructed after their dependencies and, among those that could come next, in the
  order of definition. Planning the same input twice gives the same plan.
- What was acquired is released in reverse order: when a locator is closed or dropped, when a
  constructor fails or panics halfway, and when the future of `produce_async` or `run_async` is
  dropped (then without the asynchronous releases). Every release runs, whatever the others
  return or panic with.
- A panic of a constructor is not turned into an error: it continues once everything acquired
  was released, asynchronous releases awaited.
- Modules, plans, injectors, locators and reports are `Send + Sync` and may be shared between
  threads. A locator does not change after it was produced.

## Relation to Scala distage

The phases, the names and the rule that selects bindings are those of distage. The rule was not
ported from the documentation: the answers of the released `distage-core` 1.2.25 on generated
modules were recorded, by Gore and by izumi-chibi-ts, and are replayed as ordinary tests. Of 56,459
cases on 4,000 modules, 52,885 agree and 3,574 differ in the one way listed first below. Of 51,535
cases on 3,000 modules whose sets have elements that are references, weak and not, 46,343 agree
and 5,192 differ in the same way. There is no other difference.

Deliberate differences:

1. A set element or a modification with a condition on an axis that the activation leaves open
   fails planning only if its key is needed. Upstream refuses the whole module.
2. A key that nothing binds is a planning error, unless a parent locator has it. Upstream plans it
   as an import.
3. Verification is exact and works on declared axes. On two small modules the upstream verifier
   passes although the upstream planner leaves a needed key unbound, and on another it reports a
   default binding as shadowed although the planner selects it. The inputs and the recorded answers
   are in `tests/corpus/verifier-repro.in` and `.out`.
4. Dependency cycles are errors. There are no proxies.
5. Modifications apply in the order of their definition.

A binding is identified as upstream identifies it where its implementation has no state: two
definitions with one key, tags and stateless implementation are one binding. A closure that
captures something of non-zero size, a value and a function pointer are identified by their
instance. (Gore, which cannot compare Go functions, identifies every binding by its definition.)

The role launcher and its command-line parser are ported from distage-framework, through Gore; see
[Roles](#roles) above and [docs/roles.md](docs/roles.md).

Not ported: optional dependencies, auto-sets, `Roots.Everything`, locator privacy, integration
checks, by-name parameters, automatic implementations of interfaces, effect types, configuration
binding, plugins and the testkit.

[docs/design-decisions.md](docs/design-decisions.md) gives the reasons and the rejected
alternatives, [docs/upstream-reference.md](docs/upstream-reference.md) the upstream revisions.

The ports differ most in what they can check before the program runs. From their READMEs:

| Port | Language | Checked when the program is built |
| --- | --- | --- |
| drist | Rust | the shape of every constructor and release function, and that a result fits its key, including "implements" for a trait marked with `#[drist::interface]`; verification runs in a test |
| Gore | Go | the types of constructors given through the adapters `Fn1`, `Fn2`, ...; "implements" and the rest are checked when a binding is built; verification runs in a test |
| dicxx | C++26 | the dependencies of a constructor, read by static reflection; planning and verification also run inside the compiler, in a `static_assert` |
| izumi-chibi-ts | TypeScript | the keys a constructor needs, against its parameters |
| izumi-chibi-py | Python | with mypy or pyright: that an implementation fits its key, through the signatures of the DSL |

## How it was checked

| What | How |
| --- | --- |
| Selection of bindings | 56,459 recorded answers of Scala distage on 4,000 modules, and 51,535 on 3,000 modules whose sets hold references, replayed against the solver and through `Injector::plan` |
| The solver | 28,827 solutions and 4,803 verdicts of Gore's solver on 2,403 problems, compared field by field (the last verdict, of a problem of 20,000 keys, in an ignored test) |
| Upstream tests | the cases of upstream `AxisTest`, `PlanVerifierTest` and `CliParserTest`, transcribed in `src/solver/tests` and `src/cli/tests.rs` |
| Verification | compared with planning under every complete activation: 40,000 random problems in the solver, and 4,500 random modules through the injector, on every run |
| Releases | a failure injected at every constructor call, as an error and as a panic: 1,576 plans of random modules with `produce` and again with `produce_async`, and 4,312 plans of the corpus modules with `produce` |
| Gore's tests | `tests/gore_*.rs`: the tests of Gore's core, ported, among them its transcription of upstream `SubcontextTest` |
| Command-line parser | 34,425 recorded answers of the Scala parser, and the help it renders for six schemas, byte for byte |
| Role launcher | tests of the synchronous and the asynchronous launch and of the wiring check, and Gore's role examples; two tests run the example `roles_shop` as a process (an HTTP request, and the exit status after a refused launch); not a transcription of upstream `RoleAppTest` |
| This README | every Rust block is an excerpt of a compiled and executed example, and every quoted output is compared with what the example prints |
| The tests themselves | a fixed list of 317 single changes to the library, each of which removes one stated behaviour and must fail a test (`make mutants`) |
| Review | two independent reviews, of the role launcher and of the core, each with reproductions; what they found is corrected and held by tests, or stated under [Limits](#limits) |

## Performance

Single runs on one shared machine (Intel Xeon Platinum 8468, 128 cores), on generated modules in
which three keys in ten have a binding per choice of one axis. Two runs of the same program
differed by up to half, so the numbers show orders of magnitude, nothing more.

| Operation | Size | Time |
| --- | --- | --- |
| `plan` | 1,000 keys | 2.1 ms |
| `plan` | 10,000 keys | 34 ms |
| `produce` and `close` | 1,000 components | 0.66 ms |
| `produce` and `close` | 10,000 components | 11 ms |
| `verify` | 1,000 keys, 8 axes of 3 choices (6,561 activations) | 5.2 ms |
| `verify` | 10,000 keys, 12 axes of 3 choices (531,441 activations) | 3.5 s |
| `verify` | 20,000 keys, 20 axes of 3 choices (3.5 · 10⁹ activations) | 17 s |

The first six rows are `cargo run --release --example bench`; the last is the scale test of the
solver, `cargo test --release -- --ignored`, which examined 3,249,397 pairs of a key and a partial
activation. The cost of verification depends on the module, not on the number of activations. A
module can be built that makes it exponential in the number of axes; `Verify::budget` turns that
into an incomplete report.

## Examples

- [`examples/quickstart.rs`](examples/quickstart.rs): the program quoted at the top.
- [`examples/tour.rs`](examples/tour.rs): every fragment of the sections above, compiled, run and
  checked.
- [`examples/roles_shop.rs`](examples/roles_shop.rs): a shop as a role application: an axis for the
  repository, a resource, a service and two tasks with options of their own.
- [`examples/readme_roles.rs`](examples/readme_roles.rs): the role application of the section
  "Roles".
- [`examples/with_tokio.rs`](examples/with_tokio.rs): asynchronous construction, requests and
  roles on the runtime of tokio.
- [`examples/bench.rs`](examples/bench.rs): the measurements of the section "Performance".

```sh
cargo run --example roles_shop -- :help
cargo run --example roles_shop -- :seed alice:100 bob:200 :orders
```

## Development

`nix develop` provides the Rust toolchain, `make` and the Python that the mutation tool runs on.
Without Nix, any Rust from 1.85 runs the tests.

```sh
make check      # formatting, lints, the tests (with the check of this README), and the build and tests without default features
make long       # the scale tests of the verifier
make msrv       # the tests on Rust 1.85.0, the minimum supported version
make mutants    # every listed change to the library must fail a test
cargo run --release --example bench
```

`tools/mutants` holds a fixed list of single changes to the library, each of which removes one
behaviour that the documentation states, and the tool that applies each to a copy of the tree;
[tools/mutants/README.md](tools/mutants/README.md) says how to read its result.

`tests/readme.rs` checks that every Rust block of this README and of `docs/*.md` is an excerpt of
a compiled example, and that every quoted output is what the example prints.

| Document | Content |
| --- | --- |
| [docs/activation-semantics.md](docs/activation-semantics.md) | The specification: selection, sets, reachability, subcontexts, verification, differences from upstream |
| [docs/roles.md](docs/roles.md) | Roles and the launcher: the command line, what a launch does, failures, the wiring check, differences from upstream |
| [docs/architecture.md](docs/architecture.md) | Phases, modules, the path from a definition to a component |
| [docs/design-decisions.md](docs/design-decisions.md) | Decisions, rejected alternatives, limits |
| [docs/upstream-reference.md](docs/upstream-reference.md) | Upstream revisions and sources |

## Limits

- Provisioning is sequential, also when it is asynchronous: the steps of a plan never run at the
  same time.
- Dependency cycles are rejected, not resolved.
- Subcontexts nest, and validating, planning, verifying and dropping a module recurse once per
  level of nesting: the depth of nesting is limited by the stack. So is the depth of a composition
  of functoids (`map` upon `map`), which is called and dropped link by link.
- `&Alias` with `type Alias = dyn Trait;` cannot be a parameter: write `&dyn Trait`, take
  `Arc<Alias>`, or declare `type Alias<'a> = dyn Trait + 'a`.
- A trait with a lifetime parameter or an associated type cannot be marked with
  `#[drist::interface]`; its constructors return `Arc<dyn Trait<...>>`.
- The recorded corpora cover bindings, set elements, references and modifications in small
  acyclic modules. They do not cover subcontexts.
- The role launcher reads no configuration files. An application declares options of its command
  line instead.
- Only Linux was tried.

## Licence

[MIT](LICENSE).
