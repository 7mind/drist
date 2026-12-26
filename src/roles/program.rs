//! The main function of a role application.

use std::fmt::Display;
use std::io::Write;
use std::process::ExitCode;

use super::app::App;
use super::launch::RunOptions;
use super::signal::Interrupt;

/// The exit status after a failure.
const FAILURE: u8 = 1;
/// The exit status after a second signal, as a shell reports a process ended by SIGINT.
#[cfg(feature = "signals")]
const INTERRUPTED: i32 = 130;

/// Prints what ended the launch to the standard error. A failure to write is ignored: the exit
/// status still tells the failure.
fn report(error: impl Display) {
    let _ = writeln!(std::io::stderr(), "{error}");
}

/// The command line of the process without the program name. An argument that is not Unicode
/// is refused: a role could not read it.
fn process_args() -> Result<Vec<String>, String> {
    std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|arg| format!("the argument {arg:?} is not valid Unicode"))
        })
        .collect()
}

/// Makes the first SIGINT, SIGTERM or SIGHUP request `interrupt`; a second one ends the process
/// at once.
#[cfg(feature = "signals")]
fn install_signal_handler(interrupt: &Interrupt) -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let interrupt = interrupt.clone();
    let signalled = AtomicBool::new(false);
    ctrlc::set_handler(move || {
        if signalled.swap(true, Ordering::SeqCst) {
            std::process::exit(INTERRUPTED);
        }
        interrupt.request();
    })
    .map_err(|error| format!("cannot handle SIGINT, SIGTERM and SIGHUP: {error}"))
}

#[cfg(not(feature = "signals"))]
fn install_signal_handler(_: &Interrupt) -> Result<(), String> {
    Ok(())
}

/// What `main` and `main_async` do before the launch.
fn start() -> Result<(Vec<String>, RunOptions), String> {
    let args = process_args()?;
    let interrupt = Interrupt::new();
    install_signal_handler(&interrupt)?;
    Ok((args, RunOptions::new().interrupt(interrupt)))
}

/// The main function of a role application: it launches the roles that the command line of the
/// process names with [`App::run`] and ends the process when they are done.
///
/// ```no_run
/// # use drist::module;
/// # use drist::roles::{App, bundled};
/// fn main() {
///     drist::roles::main(App::new("shop", module![bundled()]));
/// }
/// ```
///
/// With the cargo feature `signals` (a default one), the first SIGINT, SIGTERM or SIGHUP requests
/// the [`Interrupt`] of the launch, and a second one ends the process at once with status 130.
/// Without the feature no handler is installed and a signal has its default effect. The process
/// exits with status 0, or with status 1 after printing the error to the standard error.
pub fn main(app: App) -> ! {
    let code = match start() {
        Ok((args, options)) => match app.run(&args, options) {
            Ok(()) => 0,
            Err(error) => {
                report(error);
                i32::from(FAILURE)
            }
        },
        Err(message) => {
            report(message);
            i32::from(FAILURE)
        }
    };
    std::process::exit(code)
}

/// The main function of an asynchronous role application: [`main`] with [`App::run_async`].
///
/// It returns the exit status instead of ending the process, so that the runtime that polls it
/// can shut down:
///
/// ```ignore
/// #[tokio::main]
/// async fn main() -> std::process::ExitCode {
///     drist::roles::main_async(app()).await
/// }
/// ```
///
/// A second signal still ends the process at once.
pub async fn main_async(app: App) -> ExitCode {
    let (args, options) = match start() {
        Ok(started) => started,
        Err(message) => {
            report(message);
            return ExitCode::from(FAILURE);
        }
    };
    match app.run_async(&args, options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(error);
            ExitCode::from(FAILURE)
        }
    }
}
