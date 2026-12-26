//! Resources: what a constructor acquires is released in the reverse order of construction, when
//! the run ends and when a constructor fails halfway. The README quotes this program and what it
//! prints.
//!
//! Run it with `cargo run --example readme_resources`.

use std::fmt;

use drist::{Injector, Lifecycle, Module, make, module};

struct Config {
    dsn: String,
}

/// Holds a connection for as long as it lives: its destructor is its release.
struct Connection;

impl Drop for Connection {
    fn drop(&mut self) {
        println!("drop the connection");
    }
}

struct Pool {
    dsn: String,
}

impl Pool {
    fn open(config: &Config, _: &Connection) -> Pool {
        println!("open the pool {}", config.dsn);
        Pool {
            dsn: config.dsn.clone(),
        }
    }

    fn close(&self) {
        println!("close the pool {}", self.dsn);
    }
}

struct Registration {
    name: String,
}

fn register(pool: &Pool) -> Lifecycle<Registration> {
    println!("register with {}", pool.dsn);
    Lifecycle::new(
        Registration {
            name: "shop".to_string(),
        },
        || println!("deregister"),
    )
}

#[derive(Debug)]
struct Refused;

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the registry refused")
    }
}

impl std::error::Error for Refused {}

fn refuse(pool: &Pool) -> Result<Registration, Refused> {
    println!("register with {}", pool.dsn);
    Err(Refused)
}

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

fn main() {
    let injector = Injector::new();
    let served = injector.run(&app(), (), |registration: &Registration| {
        println!("serve as {}", registration.name);
    });
    println!("{served:?}");

    let broken = app().overridden_by(module![make::<Registration>().from(refuse)]);
    let served = injector.run(&broken, (), |registration: &Registration| {
        println!("serve as {}", registration.name);
    });
    match served {
        Ok(()) => println!("served"),
        Err(error) => println!("{error}"),
    }
}
