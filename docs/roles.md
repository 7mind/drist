# Roles and the launcher

Module `drist::roles` runs an application that has several entrypoints and lets every launch
choose which of them to run. Module `drist::cli` parses the command line that makes the choice.
Together they are the counterpart of the role launcher of distage-framework (`RoleAppMain`); the
differences are listed at the end.

This file says what a launch does. The reasons behind the design are in
[design-decisions.md](design-decisions.md).

## Roles

A role is a component that is started from the command line. There are two kinds, each in a
synchronous and an asynchronous form:

| Trait | Method | Kind |
| --- | --- | --- |
| `Task` | `fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError>` | does its work and ends: a migration, a report |
| `Service` | `fn start(&self, args: &EntrypointArgs) -> Result<Stop, BoxError>` | keeps running until the application is stopped: a server, a consumer |
| `AsyncTask` | `run`, an `async fn` with the same arguments | a task that is awaited |
| `AsyncService` | `start`, an `async fn` that returns `Result<AsyncStop, BoxError>` | a service that is awaited |

A task, from [`examples/readme_roles.rs`](../examples/readme_roles.rs):

```rust
impl Task for Migrate {
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        let version = args.free_args.join(" ");
        writeln!(&self.out, "migrate {} to version {version}", self.db)?;
        Ok(())
    }
}
```

`Service::start` returns once the service runs; what takes long belongs in a thread (or, for an
`AsyncService`, in a task of the application's runtime). The `Stop` it returns stops the service:
`Stop::new(f)` with a function that returns `()` or a `Result`, or `Stop::none()` when there is
nothing to stop. Dropping a `Stop` does not call it. The service of
[`examples/roles_shop.rs`](../examples/roles_shop.rs) serves from a thread, and its stop asks
the thread to end and joins it:

```rust
        let log = self.log.clone();
        Ok(Stop::new(move || -> Result<(), BoxError> {
            stop.request();
            let served = server.join().map_err(|_| "the server thread panicked")?;
            log.info("the API stopped", &[("requests", &served)]);
            Ok(())
        }))
```

For a worker that should run for the lifetime of the graph, bind a `Fiber` as a resource: its
constructor returns the `Lifecycle<Fiber>` that `drist::fork(run)` gives, which starts `run` on a
thread. The worker starts during construction, **before** tasks or services start, and its
release asks it to stop (through its `StopToken`) and joins it. A worker that ends does not stop
the launcher; use `ShutdownInitiator` if it should. For work that must wait for tasks to finish
or signal readiness, keep startup in `Service::start`.

A role is declared in a module, next to the components it uses, with a descriptor that names it:

```rust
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
```

`make_task`, `make_service`, `make_async_task` and `make_async_service` return an ordinary
`Make<T>`, so `named`, `tagged`, `from`, `from_resource` and the rest apply. The compiler checks
that the type implements the trait. The launcher finds the roles of an application by reading
its module; nothing is registered elsewhere.

- A role is identified by its name. Two components under one name are a mistake that every launch
  and `App::check` report (`DeclarationError::RoleNameClash`).
- A role may be bound under several conditions, like any component. It is then one role, and the
  activation decides which binding makes it. Every declaration of the role must agree in its
  descriptor, its kind and whether it is asynchronous; declarations that disagree are a mistake
  that every launch and `App::check` report, like a name clash. So whether a role is
  asynchronous does not depend on the activation. Whether its plan has asynchronous steps can:
  the components that one activation selects may have asynchronous constructors or releases where
  those of another have none, and only then does a launch need `run_async`.
- A binding that overrides the binding of a role with `overridden_by` replaces it as a whole. If
  the new binding is not declared with `make_task` or one of its siblings, the component is no
  longer a role.
- A descriptor with an empty name, a name that starts with a colon or contains a space, or options
  declared wrongly is a mistake that every launch reports (`DeclarationError`).

## The command line

```text
program [options of the application] :role [options of the role] [-- free arguments] :role ...
```

| Token | Meaning |
| --- | --- |
| `:name` | starts the section of the role `name`; before the first one come the options of the application |
| `--name=value`, `-name value` | an option with a value |
| `--name`, `-name` | a flag |
| `--` | what follows, up to the next `:name`, are free arguments |
| anything else | a free argument, or the value of the option before it |

The grammar and the parser are those of upstream: 34,425 command lines are parsed as the released
Scala parser parses them (`tests/cli_corpus.rs`). Two consequences of the grammar deserve to be
known: `:name` starts a role even after `--` or where a value is expected (`-l :8080` names a role
`8080`; write `--listen=:8080`), and a flag that is followed by a plain word takes the word as its
value, so a flag before free arguments needs `--` after it.

The launcher has three options:

| Option | Meaning |
| --- | --- |
| `-u axis:choice`, `--use=axis:choice` | selects a choice on an axis of the application; repeatable |
| `-ll level`, `--log-level-root=level` | the level of the log: `trace`, `debug`, `info` (the default), `warn`, `error`, `critical` |
| `-lf format`, `--log-format=format` | the format of the log: `text` (the default) or `json` |

Levels and formats are read in any case. An application adds options of its own with
`App::options`, and a role declares its options and whether it takes free arguments in its
descriptor. Options are declared with a `cli::ParserDef`, and the `ArgDef` that declaring an
option returns also reads it:

```rust
    let mut api_options = ParserDef::new();
    let listen = api_options.arg(
        "listen",
        "l",
        "the address to listen on, localhost:8080 by default",
        "<host:port>",
    );
```

```rust
        let address = args
            .find_value(&self.listen)
            .map_or("localhost:8080", |v| v.value.as_str());
```

A component reads the options of the application from the parsed command line, `RoleAppArgs`,
which the launcher provides.

A command line is refused, before anything is constructed, when

- it names a role twice, or a role that the application does not have;
- it names no role, and the application requires none;
- it has an option that nobody declared, a value for a flag, an option without its value, or free
  arguments for a role that takes none;
- a choice of `-u` is malformed, names an unknown axis or an unknown choice, or contradicts another
  choice on the same axis (the same choice twice is one choice);
- the level or the format of the log is unknown.

The refusal is `LaunchFailure::CommandLine`, whose `error` tells the case apart. Its message names
the role concerned and lists the roles or the choices there are.

## What a launch does

`App::run(args, options)` does the following, in this order.

1. It parses the command line and checks it as described above. The roles that
   `App::required_role` added are appended after those of the command line; a role that the
   command line names too is launched once, with the arguments from there.
2. It builds the activation: `App::default_activation`, with every choice of `-u` replacing the
   default on its axis. An axis left without a choice is logged as a warning; planning decides
   whether it matters.
3. It plans the roles of the launch as the roots of one plan, under that activation. What several
   roles need exists once; what none of them needs is not planned and not constructed. A plan that
   cannot be made ends the launch with the planning error, which lists every defect. `App::run`
   refuses here a launch that must be awaited (see below).
4. It constructs the components of the plan, the roles among them. If the interrupt was requested
   before this step, nothing is constructed.
5. It runs the tasks, one after another, in the order of the command line.
6. It starts the services, in the order of the command line. A launch without services ends here.
7. It waits until the `Interrupt` is requested or a component asks for the end through the
   `ShutdownInitiator`.
8. It stops the services in the reverse order of their start.
9. It releases what was acquired, in the reverse order of acquisition.

Tasks come before services whatever the order on the command line: `:api :migrate` migrates first.

The interrupt is looked at before construction, before every task, before every start of a
service and while the launch waits. It does not cut short a constructor, a task, a start or a
stop that is running. A request through `ShutdownInitiator` ends only the wait: a task that calls
`initiate` does not keep the next task from running, a service that calls it while it starts does
not keep the next service from starting, and once all have started they are stopped at once.
Gore behaves the same.

What happens when something fails:

| Failure | What the launcher does | `LaunchFailure` |
| --- | --- | --- |
| The command line is refused, or a role or the options are declared wrongly (step 1) | constructs nothing | `CommandLine`, `Declaration` |
| No plan can be made (step 3) | constructs nothing | `Library` |
| `App::run` gets a launch that must be awaited (step 3) | constructs nothing | `NeedsAsync` |
| The interrupt was requested before step 4 | constructs nothing | `InterruptedBeforeConstruction` |
| A constructor fails (step 4) | releases what was acquired | `Library`, with the key and the binding |
| A constructor panics (step 4) | releases what was acquired | none: the panic continues |
| A task fails or panics (step 5) | runs no further task, starts no service, releases | `TaskFailed`: `the task :name failed: ...` |
| The interrupt is requested before a task | the same | `Interrupted`: `interrupted before the task :name` |
| A service fails to start or panics (step 6) | starts no further service, stops those that run, releases | `ServiceStartFailed`: `the service :name failed to start: ...` |
| The interrupt is requested while services start | starts no further service, stops those that run, releases | none |
| A service fails to stop or panics (step 8) | stops the others all the same, releases | `ServiceStopFailed`: `the service :name failed to stop: ...`, for every such service |
| A release fails (step 9) | runs the other releases all the same | `Library`, with every failed release |
| `ShutdownInitiator::fail(cause)` | steps 8 and 9 | `Shutdown`: `the application was shut down: ...` |

A task, a start or a stop that panics is a failure whose cause is a `PanicError`. A constructor
that panics is not caught, as everywhere in this library: the launch releases what was acquired
and the panic continues out of `run`.

`LaunchError` lists every failure of a launch in `failures`, in the order of the steps; it prints
one per line. A cause given to `ShutdownInitiator::fail` is collected at the end of the launch,
on every path, and is listed last, whenever it was given. `ShutdownInitiator::initiate` ends the
launch without a failure. Only the first call to either counts.

### Synchronous and asynchronous launches

`App::run` is synchronous. It refuses, before anything is constructed, a launch that needs
awaiting: one that names a role declared with `make_async_task` or `make_async_service`, one in
which `:all-tasks` or `:all-roles` would run such a role, or one whose plan has asynchronous
constructors or releases (`LaunchFailure::NeedsAsync`, which names the roles and the keys).

`App::run_async` runs every launch. Its future is `Send + 'static`, needs no particular runtime
(it spawns nothing and uses no timer; the requests to stop wake it), and does not borrow its
arguments. Synchronous roles, stops, constructors and releases are called in place and block the
thread that polls it. Dropping the future before it is ready abandons the launch: the stops of
the synchronous services still run, in reverse order, and the locator releases what was acquired
as a dropped locator does, without the asynchronous releases. Asynchronous stops do not run, and
a role that was being awaited is dropped where it was.

### `roles::main` and `roles::main_async`

`drist::roles::main(app)` is `App::run` for a program: the command line is that of the process,
and the process ends when the launch does. From
[`examples/roles_shop.rs`](../examples/roles_shop.rs):

```rust
fn main() {
    drist::roles::main(shop())
}
```

- With the cargo feature `signals` (a default one, which brings the crate `ctrlc`), the first
  SIGINT, SIGTERM or SIGHUP requests the interrupt, and a second ends the process at once with
  status 130. Without the feature no handler is installed and a signal has its default effect.
- The process exits with status 0, or with status 1 after printing the error to the standard
  error (also when that cannot be written). A command-line argument that is not valid Unicode is
  such an error. A constructor that
  panics ends the process as a panic does, after the releases.

`drist::roles::main_async(app)` is the same with `App::run_async`. It returns the
`std::process::ExitCode` instead of ending the process, so that the runtime that polls it can shut
down; a second signal still ends the process at once.

## What the launcher provides

The launcher adds these components to the module of the application. A binding of the application
for the same key replaces the launcher's.

| Key | Content |
| --- | --- |
| `cli::RoleAppArgs` | the parsed command line, with the options of the application in `global_parameters` and the required roles among `roles` |
| `RolesInfo` | the roles of the application and those of this launch |
| `ActivationInfo` | the axes of the application with their choices |
| `AppInfo` | the name and the version of the application |
| `ShutdownInitiator` | ends the application from the inside |
| `Interrupt` | the request to stop that comes from outside: a signal, or the caller of `run` |
| `Logger` | the logger that `-ll` and `-lf` configure, which the launcher itself logs with |
| `Output` | where roles print what they are asked for; the standard output in a program |
| `cli::ParserSchema` | the description of the command line that `:help` prints |

The log goes to the standard error and the output of roles to the standard output, so the output
of a task can be piped. `Output` is a cloneable handle; the bytes of one `write!` are written
together, and it reports whether it is a terminal that shows colours (`:help` uses them then). An
application that binds a `Logger` of its own gets that one in its components; the launcher keeps
logging with its own.

The logger is a small one of this library, not a logging crate. A text line is
`<time> <LEVEL> <message> key=value ...`, with the time in RFC 3339, UTC, with milliseconds, and a
value or a field name in quotes when it is empty or has a space, a quote, an equals sign or a
control character; control characters in the message are escaped as in a quoted value, so one
call is always one line. A JSON line is an object with `time`, `level`, `msg` and the fields.

What tells a service to stop is its `Stop`: the launcher calls it however the application ends,
and the service ends its own threads in it, as the example above does with an `Interrupt` of its
own. The `Interrupt` component only tells that a stop was requested from outside. It is not
requested when a component calls `ShutdownInitiator`, when the launcher stops after a failure, or
with `RunOptions::exit_immediately`, so a worker that waits only on it may never end.

## Bundled roles

The module `roles::bundled()` holds three roles for an application to include.

| Role | What it does |
| --- | --- |
| `:help` | prints the options of the launcher and of the application, every role with its options, and the axes with their choices |
| `:all-tasks` | runs every task of the application, in the order of their declaration |
| `:all-roles` | starts every service of the application, in the order of their declaration, and stops them in reverse |

`:all-tasks` and `:all-roles` hand their own arguments to every role they run, without comparing
them with what the role declares. As they declare no options themselves, only free arguments can be
handed on. A role that the command line names as well runs twice. The bundled roles are not among
the roles that `:all-tasks` and `:all-roles` run. They follow the activation: a role that exists
only under another choice is left out, and a role bound under several conditions runs once. A
failure among the roles they run is the failure of the bundled role, whose cause is a
`RunAllError` that lists what failed.

The bundled roles work in both launches; in `App::run` an asynchronous role among those they would
run makes the launch `NeedsAsync`.

## Checking the wiring

`App::check` verifies in a test that the roles can be assembled under every activation. It
constructs nothing and starts nothing.

```rust
    let report = shop().check(&CheckConfig::new());
    assert!(report.ok(), "{report}");

    // the tasks only, and nothing with the production repository
    let tasks = shop().check(
        &CheckConfig::new()
            .roles("* -api -all-roles")
            .exclude_activations("repo:prod"),
    );
    assert!(tasks.ok(), "{tasks}");
```

| Method of `CheckConfig` | Syntax |
| --- | --- |
| `roles` | `*` or empty: all roles. `role1 role2`: these, with or without the colon. `* -role1 -role2`: all but these. |
| `exclude_activations` | combinations separated by `\|`; the choices of one combination separated by spaces. A combination of several choices forbids them together, not each of them. |
| `verify` | further options of `Injector::verify_with`, such as `Verify::new().allow_unused()` or `.provided::<T>()` |

The selected roles are the roots of one verification, with what the launcher provides, and the
report is that of `Injector::verify_with`: every distinct failure with a counterexample, and the
bindings that no permitted activation selects. A selection or an exclusion that cannot be
understood, a selection that leaves no role, and a mistake in the declaration of roles or options
give a report that is not `ok` and whose `invalid` list says why. The default activation and the
required roles play no part: every activation is checked. `report.into_result()?` turns the
report into an error.

The syntax of the two strings is that of upstream's `PlanCheckConfig`.

## Testing a role application

`App::run` takes the command line as a slice and its options as a value, so a test launches the
application as a user does:

```rust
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
```

`Buffer` is an in-memory sink whose clones share what was written. Without `exit_immediately` a
launch with services returns when the interrupt is requested or a component calls the
`ShutdownInitiator`; a test that wants to stop it from outside passes its own
`RunOptions::interrupt(Interrupt::new())` and requests it from another thread. An `App` is a value:
a launch does not change it, the same value may be launched again and from several threads at
once, and a test may replace its module with `App::with_module`, for example with one that
`overridden_by` changed.

## Differences from upstream

| | Upstream | Here | Why |
| --- | --- | --- | --- |
| Where roles come from | plugins found by scanning the classpath | the module that the application composes | Rust has no classpath to scan, and an explicit module is what the rest of the library works with |
| Declaring a role | `makeRole[T]` | `make_task`, `make_service`, `make_async_task`, `make_async_service` | the trait that the launcher calls is checked by the compiler for each |
| A service | a resource in the effect type of the application | `start` returns a `Stop` (`AsyncStop`) | there are no effect types |
| Configuration | `-c`, a configuration per role, `:configwriter` | none; an application declares options of its own | configuration binding is not ported |
| Undeclared options, unaccepted free arguments | ignored (listed as to do in `ParserSchema.scala`) | errors | a mistyped option should not pass silently |
| Unknown log level or format | falls back to the default | error | the same reason |
| Unknown axis or choice of `-u` | error, unless a system property says to ignore it | error | no switch was asked for |
| Logging | logstage | a small logger of this library, text or JSON lines | the standard library has no logger, and the library has no dependencies |
| Standard axes | `Mode`, `Repo`, `World`, `Scene`, with production defaults | none; `App::default_activation` | the axes of an application are its own |
| Ending from the inside | an initiator without arguments | `initiate()`, and `fail(cause)`, which makes the launch fail | a component that gives up needs a way to say why |
| Customising the launcher | overriding the bindings it is built from | the methods of `App` and of `RunOptions` | the launcher is small enough to be a value |
| The wiring check | `PlanCheck`, with the semantics of the upstream verifier | `App::check`, with the exact verification of this library | see [activation-semantics.md](activation-semantics.md) |

The same as upstream: the grammar of the command line and its parse results, the layout of the help
text, the three options of the launcher, the bundled roles and their names, tasks before services,
each in the order of the command line, the reverse order of stopping, and the exit status 1 after
a failure.

### Differences from Gore

| | Gore | drist |
| --- | --- | --- |
| Request to stop from outside | the `context.Context` of `Run` ends | an `Interrupt`: a signal in `roles::main`, or the caller's handle in `RunOptions` |
| Ending from the inside | `Initiate(cause)`, a nil cause for none | `initiate()` and `fail(cause)` |
| An interrupt during construction | cancels construction between two steps | construction completes; the interrupt is seen before the first task or start |
| A constructor that panics | becomes an error of the launch | continues after the releases |
| Several failures | joined into one error | `LaunchError::failures`, a list |
| Asynchronous roles | none | `AsyncTask`, `AsyncService`, `App::run_async`, `roles::main_async`; `App::run` refuses what must be awaited |
| Declarations of one role that disagree | the first one counts | a mistake that every launch and `App::check` report |
| Second signal | the default effect of the signal | the process exits with status 130 |
| Signals | SIGINT, SIGTERM | SIGINT, SIGTERM, SIGHUP, with the feature `signals` |
| Logger | `log/slog` | `Logger`, `Level`, `Format` of this library |

## Limits

- The launcher could not be compared with the Scala implementation by recording, as the parser
  was: upstream needs an effect type, configuration and its logger to run. It is checked by tests
  of its own (`tests/roles.rs`, `tests/roles_async.rs`, `tests/roles_check.rs`), which include the
  role examples of Gore; upstream's `RoleAppTest` was not transcribed.
- There are no configuration files.
- An option cannot be declared as required or as repeatable: a role reads the first value with
  `find_value` or all of them with `find_values`. A repeated `-ll` or `-lf` uses the first value.
- `:all-tasks` and `:all-roles` do not check the arguments they hand on, and they do not look at the
  interrupt between the roles they run.
- The launcher was tried on Linux only.
