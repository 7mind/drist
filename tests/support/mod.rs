//! What the integration tests share: a small application, declared without the macros of the
//! library so that the tests of the library do not depend on them.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::Mutex;

/// Declares a trait as an interface by hand: what `#[drist::interface]` generates.
macro_rules! interface_by_hand {
    ($name:ident) => {
        impl<T: $name + 'static> drist::Interface<T> for dyn $name {
            fn upcast(this: std::sync::Arc<T>) -> std::sync::Arc<Self> {
                this
            }
        }
        impl<'x> drist::Borrowable for dyn $name + 'x {
            type Key = dyn $name;
            type At<'a> = dyn $name + 'a;
            fn shorten<'a>(component: &'a Self::Key) -> &'a Self::At<'a> {
                component
            }
        }
    };
}

/// Declares an enumeration as an axis by hand: what `#[derive(Axis)]` generates.
macro_rules! axis_by_hand {
    ($name:ident, $axis:literal, [$($variant:ident = $choice:literal),+]) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),+ }
        impl drist::Axis for $name {
            const NAME: &'static str = $axis;
            const CHOICES: &'static [&'static str] = &[$($choice),+];
            fn index(self) -> usize {
                self as usize
            }
        }
    };
}

axis_by_hand!(Repo, "repo", [Prod = "prod", Dummy = "dummy"]);
axis_by_hand!(Mode, "mode", [Live = "live", Test = "test"]);
axis_by_hand!(World, "world", [Real = "real", Mock = "mock"]);

pub trait Repository: Send + Sync {
    fn describe(&self) -> String;
}
interface_by_hand!(Repository);

pub struct Config {
    pub dsn: String,
}

pub struct Postgres {
    pub dsn: String,
}

impl Postgres {
    pub fn connect(config: &Config) -> Postgres {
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

pub struct InMemory;

impl Repository for InMemory {
    fn describe(&self) -> String {
        "memory".to_string()
    }
}

pub struct Service {
    pub repository: Arc<dyn Repository>,
}

impl Service {
    pub fn new(repository: Arc<dyn Repository>) -> Service {
        Service { repository }
    }
}

/// A shared record of what happened, in order: constructors and release functions write to it.
#[derive(Clone, Default)]
pub struct Journal {
    lines: Arc<Mutex<Vec<String>>>,
}

impl Journal {
    pub fn new() -> Journal {
        Journal::default()
    }

    pub fn write(&self, line: impl Into<String>) {
        self.lines
            .lock()
            .expect("the journal is not poisoned")
            .push(line.into());
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .expect("the journal is not poisoned")
            .clone()
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.lines.lock().expect("the journal is not poisoned"))
    }
}

pub mod gore;
pub mod models;
