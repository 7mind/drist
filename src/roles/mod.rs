//! The role launcher: one program with several entrypoints, of which every launch runs those
//! that its command line names.
//!
//! A role is a component that is started from the command line. A [`Task`] does its work and
//! ends; a [`Service`] keeps running until the application is stopped. [`AsyncTask`] and
//! [`AsyncService`] are their asynchronous forms. Roles are declared in the modules of the
//! application, next to the components they use, with [`make_task`], [`make_service`],
//! [`make_async_task`] or [`make_async_service`] and a [`Descriptor`] that names them. The
//! launcher finds them by reading the module; nothing is registered elsewhere.
//!
//! ```
//! use std::io::Write;
//! use drist::{BoxError, make, module};
//! use drist::cli::EntrypointArgs;
//! use drist::roles::{App, Buffer, Descriptor, Output, RunOptions, Service, Stop, Task, bundled,
//!     make_service, make_task};
//!
//! struct Database { name: String }
//!
//! struct Migrate { db: String, out: Output }
//! impl Task for Migrate {
//!     fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
//!         writeln!(&self.out, "migrate {} to {}", self.db, args.free_args.join(" "))?;
//!         Ok(())
//!     }
//! }
//!
//! struct Api { out: Output }
//! impl Service for Api {
//!     fn start(&self, _: &EntrypointArgs) -> Result<Stop, BoxError> {
//!         writeln!(&self.out, "serving")?;
//!         let out = self.out.clone();
//!         Ok(Stop::new(move || writeln!(&out, "stopped")))
//!     }
//! }
//!
//! let shop = App::new("shop", module![
//!     make::<Database>().from(|| Database { name: "postgres".to_string() }),
//!     make_task::<Migrate>(Descriptor::new("migrate").free_args())
//!         .from(|db: &Database, out: &Output| Migrate { db: db.name.clone(), out: out.clone() }),
//!     make_service::<Api>(Descriptor::new("api").doc("serve the API"))
//!         .from(|out: &Output| Api { out: out.clone() }),
//!     bundled(), // :help, :all-tasks, :all-roles
//! ]);
//!
//! let out = Buffer::new();
//! shop.run(
//!     &[":api", ":migrate", "42"],
//!     RunOptions::new()
//!         .output(out.clone())
//!         .log(std::io::sink())
//!         .exit_immediately(), // do not wait for a request to stop
//! )?;
//! // tasks run first, then the services start; they are stopped in reverse
//! assert_eq!(out.contents(), "migrate postgres to 42\nserving\nstopped\n");
//! # Ok::<(), drist::roles::LaunchError>(())
//! ```
//!
//! In a program, `fn main() { drist::roles::main(shop) }` launches what the command line of the
//! process names:
//!
//! ```text
//! shop -u repo:dummy :migrate 42 :api --listen=:8080
//! ```
//!
//! # The command line
//!
//! ```text
//! program [options of the application] :role [options of the role] [-- free arguments] :role ...
//! ```
//!
//! The syntax is that of [`cli`](crate::cli). The launcher has three options: `-u axis:choice`
//! (`--use`, repeatable) selects a choice on an axis of the application; `-ll level`
//! (`--log-level-root`) sets the level of the log, one of `trace`, `debug`, `info` (the
//! default), `warn`, `error`, `critical`; `-lf format` (`--log-format`) sets its format, `text`
//! (the default) or `json`. Given more than once, `-ll` and `-lf` take their first value and do
//! not check the others. An application adds options with [`App::options`], and a role declares
//! its options and whether it takes free arguments in its descriptor.
//!
//! A command line is refused, before anything is constructed, when it names a role twice or a
//! role the application does not have; when it names no role and the application requires
//! none; when it has an option that nobody declared, a value for a flag, an option without its
//! value, or free arguments for a role that takes none; when a choice of `-u` is malformed,
//! names an unknown axis or choice, or contradicts another choice of the same axis; when the
//! level or the format of the log is unknown.
//!
//! # What a launch does
//!
//! 1. It parses the command line and checks it. The roles of [`App::required_role`] are added
//!    after those of the command line; a role that the command line names too is launched once,
//!    with the arguments from there.
//! 2. It builds the activation: [`App::default_activation`], with every choice of `-u`
//!    replacing the default on its axis.
//! 3. It plans the roles as the roots of one plan. What several roles need exists once; what
//!    none of them needs is not constructed.
//! 4. It constructs the components of the plan, the roles among them.
//! 5. It runs the tasks, one after another, in the order of the command line.
//! 6. It starts the services, in the order of the command line. A launch without services ends
//!    here.
//! 7. It waits until the [`Interrupt`] is requested or a component asks for the end through the
//!    [`ShutdownInitiator`].
//! 8. It stops the services in the reverse order of their start.
//! 9. It releases what was acquired, in the reverse order of acquisition.
//!
//! | Failure | What the launcher does | [`LaunchFailure`] |
//! | --- | --- | --- |
//! | a constructor fails (step 4) | releases what was acquired | `Library` |
//! | a constructor panics (step 4) | releases what was acquired | the panic continues |
//! | a task fails or panics (step 5) | runs no further task, starts no service, releases | `TaskFailed` |
//! | the interrupt is requested between two tasks | the same | `Interrupted` |
//! | a service fails to start or panics (step 6) | starts no further service, stops those that run, releases | `ServiceStartFailed` |
//! | the interrupt is requested while services start | starts no further service, stops those that run, releases | none |
//! | a service fails to stop or panics (step 8) | stops the others all the same, releases | `ServiceStopFailed`, for each |
//! | a release fails (step 9) | runs the other releases all the same | `Library` |
//! | [`ShutdownInitiator::fail`] | steps 8 and 9 | `Shutdown`, after the other failures |
//!
//! # What the launcher provides
//!
//! The launcher adds these components to the module of the application; a binding of the
//! application for the same key replaces the launcher's.
//!
//! | Key | Content |
//! | --- | --- |
//! | [`RoleAppArgs`](crate::cli::RoleAppArgs) | the parsed command line, required roles included |
//! | [`RolesInfo`] | the roles of the application and those of this launch |
//! | [`ActivationInfo`] | the axes of the application with their choices |
//! | [`AppInfo`] | the name and the version of the application |
//! | [`ShutdownInitiator`] | ends the application from the inside |
//! | [`Interrupt`] | the request to stop that came from outside |
//! | [`Logger`] | the logger that `-ll` and `-lf` configure, which the launcher itself logs with |
//! | [`Output`] | where roles print what they are asked for |
//! | [`ParserSchema`](crate::cli::ParserSchema) | the description of the command line that `:help` prints |
//!
//! The log goes to the standard error and the output of roles to the standard output, so the
//! output of a task can be piped. An application that binds a [`Logger`] of its own gets that
//! one in its components; the launcher keeps logging with its own.
//!
//! # Checking the wiring
//!
//! [`App::check`] verifies in a test, without constructing anything, that the roles can be
//! assembled under every activation.

mod activation;
mod app;
mod bundled;
mod call;
mod check;
mod error;
mod info;
mod launch;
mod logger;
mod output;
mod program;
mod role;
mod signal;

pub use app::App;
pub use bundled::{all_roles_descriptor, all_tasks_descriptor, bundled, help_descriptor};
pub use check::CheckConfig;
pub use error::{
    ChoiceError, CommandLineError, DeclarationError, LaunchError, LaunchFailure, RoleDifference,
    RunAllError, RunAllFailure,
};
pub use info::{ActivationInfo, AppInfo, RoleBinding, RolesInfo};
pub use launch::RunOptions;
pub use logger::{Format, Level, Logger, ParseFormatError, ParseLevelError};
pub use output::{Buffer, Output};
pub use program::{main, main_async};
pub use role::{
    AsyncService, AsyncStop, AsyncTask, Descriptor, RoleKind, Service, Stop, Task,
    make_async_service, make_async_task, make_service, make_task,
};
pub use signal::{Interrupt, ShutdownInitiator};
