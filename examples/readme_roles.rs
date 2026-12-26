//! A role application in one file: a task and a service that share a database, an axis that
//! chooses the database, and the bundled roles.
//!
//! ```text
//! cargo run --example readme_roles -- :help
//! cargo run --example readme_roles -- :migrate 42
//! cargo run --example readme_roles -- -u repo:prod :migrate 42 :api --listen=:8080
//! ```

use std::io::Write;

use drist::cli::{ArgDef, EntrypointArgs, ParserDef};
use drist::roles::{
    App, Buffer, CheckConfig, Descriptor, Output, RunOptions, Service, ShutdownInitiator, Stop,
    Task, bundled, make_service, make_task,
};
use drist::{Axis, BoxError, make, module};

// A component that both roles use.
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

// Migrate is a task: it does its work and ends.
struct Migrate {
    db: String,
    out: Output,
}

impl Task for Migrate {
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        let version = args.free_args.join(" ");
        writeln!(&self.out, "migrate {} to version {version}", self.db)?;
        Ok(())
    }
}

// Api is a service: it runs until the application is stopped. This one answers a single
// request and then asks the application to stop, so that the example ends by itself.
struct Api {
    db: String,
    out: Output,
    shutdown: ShutdownInitiator,
    listen: ArgDef,
}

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

/// What a test of the application checks: every role can be assembled under every activation.
/// Nothing is constructed.
fn check_the_wiring() {
    let report = shop().check(&CheckConfig::new());
    assert!(report.ok(), "{report}");

    // the tasks only, and nothing with the production repository
    let tasks = shop().check(
        &CheckConfig::new()
            .roles("* -api -all-roles")
            .exclude_activations("repo:prod"),
    );
    assert!(tasks.ok(), "{tasks}");
}

/// A test launches the application as a user does, and reads what the roles printed.
fn launch_in_a_test() {
    let out = Buffer::new();
    let launched = shop().run(
        &[
            "-u",
            "repo:prod",
            ":api",
            "--listen=:9090",
            ":migrate",
            "42",
        ],
        RunOptions::new()
            .output(out.clone()) // what roles print
            .log(std::io::sink()) // the log of the launcher
            .exit_immediately(), // stop the services as soon as they have started
    );
    assert!(launched.is_ok(), "{launched:?}");
    assert_eq!(
        out.contents(),
        "connect to postgres\n\
         migrate postgres to version 42\n\
         serve postgres on :9090\n\
         answer a request from postgres\n\
         stop serving\n\
         disconnect from postgres\n"
    );
}

fn main() {
    check_the_wiring();
    launch_in_a_test();
    drist::roles::main(shop())
}
