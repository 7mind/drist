//! The roles that come with the launcher: `:help`, `:all-tasks` and `:all-roles`.

use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;

use crate::cli::{EntrypointArgs, ParserSchema, make_docs};
use crate::component::BoxError;
use crate::module;
use crate::module::Module;
use crate::set::Set;

use super::call::{
    Running, StopFn, run_task_async, run_task_sync, start_service_async, start_service_sync,
    stop_async, stop_sync,
};
use super::error::{RunAllError, RunAllFailure};
use super::output::Output;
use super::role::{
    AsyncStop, Descriptor, DualService, DualTask, RoleFuture, ServiceImpl, Stop, Task, TaskImpl,
    make_bundled_task, make_dual_service, make_dual_task,
};

/// The descriptor of `:help`.
pub fn help_descriptor() -> Descriptor {
    Descriptor::new("help").doc("show commandline help")
}

/// The descriptor of `:all-tasks`.
pub fn all_tasks_descriptor() -> Descriptor {
    Descriptor::new("all-tasks")
        .doc("run all tasks of the application (but not the bundled ones), each with these arguments")
        .free_args()
}

/// The descriptor of `:all-roles`.
pub fn all_roles_descriptor() -> Descriptor {
    Descriptor::new("all-roles")
        .doc("run all services of the application (but not the bundled ones), each with these arguments")
        .free_args()
}

/// A module with the roles that come with the launcher, for an application to include:
///
/// - `:help` prints the options of the launcher and of the application, the roles with their
///   options, and the axes with their choices;
/// - `:all-tasks` runs every task of the application, in the order of their declaration;
/// - `:all-roles` starts every service of the application, in the order of their declaration,
///   and stops them in reverse.
///
/// `:all-tasks` and `:all-roles` hand their own free arguments to every role they run, without
/// comparing them with what the role declares. A role that the command line names as well runs
/// twice. The bundled roles are not among the roles they run. They do not look at the
/// [`Interrupt`](super::Interrupt) between the roles they run: a request to stop that comes while
/// they run is seen by the launcher when they are done.
///
/// The bundled roles work in both launches. In [`App::run`](super::App::run), an application
/// whose tasks or services include asynchronous ones that `:all-tasks` or `:all-roles` would
/// have to run is refused before anything is constructed
/// ([`LaunchFailure::NeedsAsync`](super::LaunchFailure::NeedsAsync)); in
/// [`App::run_async`](super::App::run_async) they run roles of both kinds.
pub fn bundled() -> Module {
    module![
        make_bundled_task::<Help>(help_descriptor()).from(|schema: &ParserSchema, out: &Output| {
            Help {
                schema: schema.clone(),
                out: out.clone(),
            }
        }),
        make_dual_task::<RunAllTasks>(all_tasks_descriptor())
            .from(|tasks: Arc<Set<TaskEntry>>| RunAllTasks { tasks }),
        make_dual_service::<RunAllRoles>(all_roles_descriptor())
            .from(|services: Arc<Set<ServiceEntry>>| RunAllRoles { services }),
    ]
}

/// Marks an element of the set of all tasks or all services with the role it stands for.
#[derive(Clone, PartialEq)]
pub(crate) struct EntryTag {
    pub role: String,
    pub is_async: bool,
}

/// An element of the set of all tasks of the application. A role with several conditional
/// bindings has an element per binding, so the same name can occur more than once.
pub(crate) struct TaskEntry {
    pub id: String,
    pub task: TaskImpl,
}

/// An element of the set of all services of the application; see [`TaskEntry`].
pub(crate) struct ServiceEntry {
    pub id: String,
    pub service: ServiceImpl,
}

struct Help {
    schema: ParserSchema,
    out: Output,
}

impl Task for Help {
    fn run(&self, _: &EntrypointArgs) -> Result<(), BoxError> {
        writeln!(&self.out, "{}", make_docs(&self.schema, self.out.colors()))?;
        Ok(())
    }
}

/// Each name once, the first element of a name.
fn unique<T>(entries: &[Arc<T>], id: impl Fn(&T) -> &str) -> Vec<&T> {
    let mut seen = HashSet::new();
    entries
        .iter()
        .map(|e| &**e)
        .filter(|e| seen.insert(id(e).to_string()))
        .collect()
}

struct RunAllTasks {
    tasks: Arc<Set<TaskEntry>>,
}

fn task_failed(role: &str, cause: BoxError) -> BoxError {
    Box::new(RunAllError {
        failures: vec![RunAllFailure::TaskFailed {
            role: role.to_string(),
            cause,
        }],
    })
}

impl DualTask for RunAllTasks {
    fn run_sync(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        for entry in unique(&self.tasks, |e| &e.id) {
            run_task_sync(&entry.task, args).map_err(|cause| task_failed(&entry.id, cause))?;
        }
        Ok(())
    }

    fn run_async<'a>(&'a self, args: &'a EntrypointArgs) -> RoleFuture<'a, Result<(), BoxError>> {
        Box::pin(async move {
            for entry in unique(&self.tasks, |e| &e.id) {
                run_task_async(&entry.task, args)
                    .await
                    .map_err(|cause| task_failed(&entry.id, cause))?;
            }
            Ok(())
        })
    }
}

struct RunAllRoles {
    services: Arc<Set<ServiceEntry>>,
}

/// Turns the failures of stopping into the error of a stop, or of a start that failed.
fn outcome(failures: Vec<RunAllFailure>) -> Result<(), BoxError> {
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Box::new(RunAllError { failures }))
    }
}

fn stop_all_sync(running: Vec<(String, StopFn)>) -> Vec<RunAllFailure> {
    let mut failures = Vec::new();
    for (role, stop) in running.into_iter().rev() {
        if let Err(cause) = stop_sync(stop) {
            failures.push(RunAllFailure::ServiceStopFailed { role, cause });
        }
    }
    failures
}

/// Stops the services in reverse order. Those not stopped yet stay in `running`, which stops the
/// synchronous ones if this future is dropped.
async fn stop_all_async(mut running: Running) -> Vec<RunAllFailure> {
    let mut failures = Vec::new();
    while let Some((role, stop)) = running.services.pop() {
        if let Err(cause) = stop_async(stop).await {
            failures.push(RunAllFailure::ServiceStopFailed { role, cause });
        }
    }
    failures
}

impl DualService for RunAllRoles {
    fn start_sync(&self, args: &EntrypointArgs) -> Result<Stop, BoxError> {
        let mut running = Vec::new();
        for entry in unique(&self.services, |e| &e.id) {
            match start_service_sync(&entry.service, args) {
                Ok(Some(stop)) => running.push((entry.id.clone(), stop)),
                Ok(None) => {}
                Err(cause) => {
                    // what started is stopped, and the start fails
                    let mut failures = vec![RunAllFailure::ServiceStartFailed {
                        role: entry.id.clone(),
                        cause,
                    }];
                    failures.extend(stop_all_sync(running));
                    return outcome(failures).map(|()| Stop::none());
                }
            }
        }
        Ok(Stop::new(move || outcome(stop_all_sync(running))))
    }

    fn start_async<'a>(
        &'a self,
        args: &'a EntrypointArgs,
    ) -> RoleFuture<'a, Result<AsyncStop, BoxError>> {
        Box::pin(async move {
            let mut running = Running::new();
            for entry in unique(&self.services, |e| &e.id) {
                match start_service_async(&entry.service, args).await {
                    Ok(Some(stop)) => running.services.push((entry.id.clone(), stop)),
                    Ok(None) => {}
                    Err(cause) => {
                        let mut failures = vec![RunAllFailure::ServiceStartFailed {
                            role: entry.id.clone(),
                            cause,
                        }];
                        failures.extend(stop_all_async(running).await);
                        return outcome(failures).map(|()| AsyncStop::none());
                    }
                }
            }
            Ok(AsyncStop::new(move || async move {
                outcome(stop_all_async(running).await)
            }))
        })
    }
}
