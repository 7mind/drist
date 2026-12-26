//! drist on the multi-threaded runtime of tokio: a repository that is connected and closed
//! asynchronously, requests served from spawned tasks, and a launch of asynchronous roles.
//!
//! The library needs no runtime of its own: its futures are `Send`, so they run wherever the
//! application spawns them. Run this with `cargo run --example with_tokio`.

use std::sync::Arc;
use std::time::Duration;

use drist::cli::EntrypointArgs;
use drist::roles::{
    App, AsyncService, AsyncStop, AsyncTask, Descriptor, Interrupt, RunOptions, make_async_service,
    make_async_task,
};
use drist::{
    Axis, BoxError, Component, Error, Injector, Module, Roots, Subcontext, make, make_subcontext,
    module,
};

#[drist::interface]
trait Repository: Send + Sync + 'static {
    fn describe(&self) -> String;
}

struct Postgres {
    dsn: String,
}

impl Postgres {
    // An asynchronous constructor takes what it needs as `Arc<T>`.
    async fn connect(config: Arc<Config>) -> Result<Postgres, std::io::Error> {
        tokio::time::sleep(Duration::from_millis(1)).await;
        println!("connected to {}", config.dsn);
        Ok(Postgres {
            dsn: config.dsn.clone(),
        })
    }

    // An asynchronous release receives the component the same way.
    async fn disconnect(self: Arc<Self>) {
        tokio::time::sleep(Duration::from_millis(1)).await;
        println!("disconnected from {}", self.dsn);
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

#[derive(Clone)]
struct Config {
    dsn: String,
}

#[derive(Component)]
struct Service {
    repository: Arc<dyn Repository>,
}

/// What every request brings with it.
struct RequestId(u64);

#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

fn components() -> Module {
    module![
        make::<Config>().from_value(Config {
            dsn: "db.internal/shop".to_string()
        }),
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from_resource(Postgres::connect, Postgres::disconnect),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(|| InMemory),
        make::<Service>(),
        // made anew for every request, from the request and the components of the application
        make_subcontext::<String>(module![make::<String>().from(
            |id: &RequestId, service: &Service| {
                format!(
                    "request {} answered from {}",
                    id.0,
                    service.repository.describe()
                )
            }
        )])
        .local::<RequestId>(),
    ]
}

/// Produces the application, serves four requests from four tasks, and closes it.
async fn serve_requests(injector: Injector) -> Result<Vec<String>, Error> {
    let plan = injector.plan(&components(), Repo::Prod, Roots::of::<Subcontext<String>>())?;
    let locator = injector.produce_async(&plan).await?;
    let requests = locator.get::<Subcontext<String>>()?;
    let tasks: Vec<_> = (1..=4)
        .map(|id| {
            let requests = Arc::clone(&requests);
            tokio::spawn(async move {
                requests
                    .provide(RequestId(id))
                    .run_async(|answer| async move { (*answer).clone() })
                    .await
            })
        })
        .collect();
    let mut answers = Vec::new();
    for task in tasks {
        answers.push(task.await.expect("a request does not panic")?);
    }
    drop(requests);
    locator.close_async().await?;
    Ok(answers)
}

// The same components behind two asynchronous roles.

struct Migrate {
    service: Arc<Service>,
}

impl AsyncTask for Migrate {
    async fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        tokio::time::sleep(Duration::from_millis(1)).await;
        println!(
            "migrated {} to version {}",
            self.service.repository.describe(),
            args.free_args.join(" ")
        );
        Ok(())
    }
}

struct Api {
    service: Arc<Service>,
}

impl AsyncService for Api {
    async fn start(&self, _: &EntrypointArgs) -> Result<AsyncStop, BoxError> {
        // What keeps running is a task of the runtime; the stop ends it and waits for it.
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let repository = self.service.repository.describe();
        println!("api serves from {repository}");
        let server = tokio::spawn(async move {
            let _ = stopped.await;
            println!("api stopped");
        });
        Ok(AsyncStop::new(move || async move {
            let _ = stop.send(());
            server.await
        }))
    }
}

fn shop() -> App {
    App::new(
        "shop",
        module![
            components(),
            make_async_task::<Migrate>(Descriptor::new("migrate").free_args())
                .from(|service: Arc<Service>| Migrate { service }),
            make_async_service::<Api>(Descriptor::new("api"))
                .from(|service: Arc<Service>| Api { service }),
        ],
    )
    .default_activation(Repo::Prod)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let injector = Injector::new();

    // Both assemblies are checked before anything connects.
    let report = injector.verify(&components(), Roots::of::<Subcontext<String>>());
    assert!(report.ok(), "{report}");

    // The futures of the library are `Send`: this one runs on a spawned task.
    for answer in tokio::spawn(serve_requests(injector.clone())).await?? {
        println!("{answer}");
    }

    // The assembly without anything asynchronous needs no runtime at all, and the synchronous
    // call refuses the other one before anything runs.
    let describe = |service: &Service| service.repository.describe();
    println!(
        "synchronously: {}",
        injector.run(&components(), Repo::Dummy, describe)?
    );
    assert!(injector.run(&components(), Repo::Prod, describe).is_err());

    // A launch of the roles, stopped from outside as a signal would stop it.
    let interrupt = Interrupt::new();
    let launch = tokio::spawn(shop().run_async(
        &["-ll", "error", ":migrate", "42", ":api"],
        RunOptions::new().interrupt(interrupt.clone()),
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    interrupt.request();
    launch.await??;
    Ok(())
}
