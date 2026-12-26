# drist: distage for Rust

## The idea in one file

This is [`examples/quickstart.rs`](examples/quickstart.rs):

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
