//! The synchronous launch of a role application.

#[path = "roles/common.rs"]
mod common;

use std::io::Write;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use drist::cli::{ParserDef, RoleAppArgs, RoleArgs, UsageProblem};
use drist::roles::{
    ActivationInfo, App, AppInfo, Buffer, ChoiceError, CommandLineError, DeclarationError,
    Descriptor, Format, Interrupt, LaunchFailure, Level, Logger, Output, RoleKind, RolesInfo,
    RunAllError, RunAllFailure, RunOptions, ShutdownInitiator, bundled, make_service, make_task,
};
use drist::{
    BoxError, DIKey, Error, IssueKind, PanicError, ProvisioningFailure, ReleaseFailure, make,
    module,
};

use common::*;

#[derive(Debug)]
struct Boom;

impl std::fmt::Display for Boom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("boom")
    }
}

impl std::error::Error for Boom {}

fn boom() -> BoxError {
    Box::new(Boom)
}

fn is_boom(cause: &BoxError) -> bool {
    cause.downcast_ref::<Boom>().is_some()
}

fn panic_message(cause: &BoxError) -> Option<&str> {
    cause.downcast_ref::<PanicError>().map(PanicError::message)
}

fn task_key(id: &str) -> DIKey {
    DIKey::named::<TestTask>(id)
}

// ---- launching ----

/// Upstream "be able to start roles": the roles of the command line are started, with what they
/// need, and everything is released in the reverse order.
#[test]
fn the_roles_of_the_command_line_start_with_what_they_need() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "db", &[]),
            resource(&j, "cache", &["db"]),
            resource(&j, "unused", &[]),
            task_role(&j, "migrate", &["db"]),
            service_role(&j, "api", &["cache"]),
            service_role(&j, "other", &["unused"]),
        ],
    );
    run(&app, &[":api", ":migrate"]).ok();
    // the task runs first although the service is named first; what no selected role needs is
    // not made
    j.expect(&[
        "open db",
        "open cache",
        "task migrate()",
        "start api()",
        "stop api",
        "close cache",
        "close db",
    ]);
}

#[test]
fn tasks_run_before_services_each_in_the_order_of_the_command_line() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            task_role(&j, "t1", &[]),
            task_role(&j, "t2", &[]),
            service_role(&j, "s1", &[]),
            service_role(&j, "s2", &[]),
            service_role(&j, "s3", &[]),
        ],
    );
    run(
        &app,
        &[
            ":s2", "--port=1", "x", ":t2", "-f", ":s1", ":t1", "-p", "2", "--", "-free", ":s3",
        ],
    )
    .ok();
    j.expect(&[
        "task t2(-f)",
        "task t1(-free,p=2)",
        "start s2(x,port=1)",
        "start s1()",
        "start s3()",
        "stop s3",
        "stop s1",
        "stop s2",
    ]);
}

/// A role finds its options under either of their names.
#[test]
fn a_role_reads_its_options() {
    let seen = Arc::new(Mutex::new(None));
    let options = role_options();
    let read = {
        let seen = Arc::clone(&seen);
        TestTask::doing(&Journal::new(), "read", move |args| {
            let port = args.find_value(&options.port).map(|v| v.value.clone());
            *seen.lock().unwrap() = Some((port, args.has_flag(&options.force)));
            Ok(())
        })
    };
    let app = App::new(
        "test",
        module![make_task::<TestTask>(descriptor("read")).from_value(read)],
    );
    run(&app, &[":read", "-p", "8080", "--force"]).ok();
    assert_eq!(
        *seen.lock().unwrap(),
        Some((Some("8080".to_string()), true))
    );
}

#[test]
fn required_roles_run_after_those_of_the_command_line() {
    let default_args = RoleArgs {
        role: "always".to_string(),
        role_parameters: drist::cli::EntrypointArgs {
            free_args: vec!["default".to_string()],
            ..Default::default()
        },
    };
    let required = |module| {
        App::new("test", module)
            .required_role(default_args.clone())
            .required_role(RoleArgs {
                role: "always".to_string(),
                ..Default::default()
            })
    };
    let j = Journal::new();
    let app = required(module![
        task_role(&j, "always", &[]),
        task_role(&j, "extra", &[]),
        service_role(&j, "svc", &[]),
    ]);
    run(&app, &[":extra"]).ok();
    // after the roles of the command line, once
    j.expect(&["task extra()", "task always(default)"]);

    // named on the command line, the role takes its arguments from there
    let j = Journal::new();
    let app = required(module![
        task_role(&j, "always", &[]),
        task_role(&j, "extra", &[])
    ]);
    run(&app, &[":always", "mine", ":extra"]).ok();
    j.expect(&["task always(mine)", "task extra()"]);

    // the required roles alone are enough to launch
    let j = Journal::new();
    let app = required(module![task_role(&j, "always", &[])]);
    run(&app, &[]).ok();
    j.expect(&["task always(default)"]);
}

fn command_line_error(outcome: &Outcome) -> &CommandLineError {
    match outcome.failure() {
        LaunchFailure::CommandLine { error, .. } => error,
        other => panic!("not a refused command line: {other:?}"),
    }
}

fn usage_problems(error: &CommandLineError) -> (Option<&str>, &[UsageProblem]) {
    match error {
        CommandLineError::GlobalArguments(usage) => (None, &usage.problems),
        CommandLineError::RoleArguments { role, error } => (Some(role), &error.problems),
        other => panic!("not a usage error: {other:?}"),
    }
}

#[test]
fn command_lines_that_do_not_fit_are_refused_before_anything_is_made() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            task_role(&j, "known", &["r"]),
            service_role(&j, "svc", &["r"]),
            make_task::<TestTask>(Descriptor::new("strict"))
                .named("strict")
                .from_value(TestTask::new(&j, "strict")),
            make::<i32>().tagged(Repo::Prod).from_value(1),
        ],
    );
    let refused = |args: &[&str]| command_line_error(&run(&app, args)).clone();

    assert_eq!(
        refused(&[":nope", ":known", ":neither"]),
        CommandLineError::UnknownRoles {
            roles: vec!["nope".to_string(), "neither".to_string()]
        }
    );
    assert_eq!(refused(&[]), CommandLineError::NoRoles);
    assert_eq!(refused(&["-u", "repo:prod"]), CommandLineError::NoRoles);
    match refused(&[":known", ":svc", ":known"]) {
        CommandLineError::DuplicatedRoles(duplicated) => {
            assert_eq!(duplicated.roles, ["known"])
        }
        other => panic!("{other:?}"),
    }

    let usage = |args: &[&str]| {
        let error = refused(args);
        let (role, problems) = usage_problems(&error);
        (role.map(str::to_string), problems.to_vec())
    };
    let (role, problems) = usage(&["-x", ":known"]);
    assert_eq!(role, None);
    assert!(matches!(&problems[..], [UsageProblem::UnknownOption { name }] if name == "x"));
    let (_, problems) = usage(&["stray", ":known"]);
    assert!(
        matches!(&problems[..], [UsageProblem::UnexpectedArguments { args }] if args == &["stray"])
    );
    let (_, problems) = usage(&["-u", ":known"]);
    assert!(
        matches!(&problems[..], [UsageProblem::MissingValue { option }] if option.long == "use")
    );
    let (role, problems) = usage(&[":known", "--nope=1"]);
    assert_eq!(role.as_deref(), Some("known"));
    assert!(matches!(&problems[..], [UsageProblem::UnknownOption { name }] if name == "nope"));
    let (_, problems) = usage(&[":known", "-p"]);
    assert!(
        matches!(&problems[..], [UsageProblem::MissingValue { option }] if option.long == "port")
    );
    let (_, problems) = usage(&[":known", "-f", "x"]);
    assert!(matches!(
        &problems[..],
        [UsageProblem::UnexpectedValue { option, value }] if option.long == "force" && value == "x"
    ));
    let (role, problems) = usage(&[":strict", "free"]);
    assert_eq!(role.as_deref(), Some("strict"));
    assert!(matches!(
        &problems[..],
        [UsageProblem::UnexpectedArguments { .. }]
    ));
    let (_, problems) = usage(&[":strict", "-f"]);
    assert!(matches!(&problems[..], [UsageProblem::UnknownOption { name }] if name == "f"));

    match refused(&["-ll", "loud", ":known"]) {
        CommandLineError::LogLevel(error) => assert_eq!(error.value, "loud"),
        other => panic!("{other:?}"),
    }
    match refused(&["--log-format=xml", ":known"]) {
        CommandLineError::LogFormat(error) => assert_eq!(error.value, "xml"),
        other => panic!("{other:?}"),
    }
    // nothing ran and nothing was constructed for any of them
    j.expect(&[]);

    let empty = App::new("test", module![make::<i32>().from_value(1)]);
    assert_eq!(
        command_line_error(&run(&empty, &[":x"])),
        &CommandLineError::UnknownRoles {
            roles: vec!["x".to_string()]
        }
    );
    assert_eq!(
        command_line_error(&run(&empty, &[])),
        &CommandLineError::NoRoles
    );
}

/// Upstream "reject roles whose ids clash, failing early in the launcher lifecycle".
#[test]
fn two_components_under_one_role_name_are_refused() {
    let j = Journal::new();
    let d = descriptor("clashing");
    let app = App::new(
        "test",
        module![
            make_task::<TestTask>(d.clone())
                .named("a")
                .from_value(TestTask::new(&j, "a")),
            make_service::<TestService>(d.clone())
                .named("b")
                .from_value(TestService::new(&j, "b")),
            task_role(&j, "fine", &["r"]),
            resource(&j, "r", &[]),
        ],
    );
    match run(&app, &[":fine"]).failure() {
        LaunchFailure::Declaration(DeclarationError::RoleNameClash {
            role,
            first,
            second,
        }) => {
            assert_eq!(role, "clashing");
            assert_eq!(first.0, task_key("a"));
            assert_eq!(second.0, DIKey::named::<TestService>("b"));
            assert!(first.1.file().ends_with("roles.rs"), "{}", first.1);
        }
        other => panic!("{other:?}"),
    }
    j.expect(&[]);

    // one component under one name, bound differently under different conditions, is one role
    let j = Journal::new();
    let conditional = App::new(
        "test",
        module![
            make_task::<TestTask>(d.clone())
                .tagged(Repo::Prod)
                .from_value(TestTask::new(&j, "prod")),
            make_task::<TestTask>(d)
                .tagged(Repo::Dummy)
                .from_value(TestTask::new(&j, "dummy")),
        ],
    );
    run(&conditional, &["-u", "repo:dummy", ":clashing"]).ok();
    j.expect(&["task dummy()"]);
}

#[test]
fn descriptors_declared_wrongly_are_refused() {
    let j = Journal::new();
    let mut twice = ParserDef::new();
    twice.flag("x", "", "");
    twice.flag("x", "", "");
    let launch = |d: Descriptor| {
        let app = App::new(
            "test",
            module![
                make_task::<TestTask>(d).from_value(TestTask::new(&j, "bad")),
                task_role(&j, "fine", &[]),
            ],
        );
        match run(&app, &[":fine"]).failure() {
            LaunchFailure::Declaration(error) => error.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert!(matches!(
        launch(Descriptor::new("")),
        DeclarationError::EmptyRoleName { origin, .. } if origin.file().ends_with("roles.rs")
    ));
    for name in [":colon", "two words"] {
        assert!(matches!(
            launch(Descriptor::new(name)),
            DeclarationError::MalformedRoleName { role, .. } if role == name
        ));
    }
    match launch(Descriptor::new("opts").options(&twice)) {
        DeclarationError::RoleOptions { role, errors, .. } => {
            assert_eq!(role, "opts");
            assert_eq!(errors.mistakes.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    j.expect(&[]);
}

// ---- activation ----

fn activation_app(j: &Journal) -> App {
    let show = {
        let j = j.clone();
        move |repo: &String, world: &String| {
            let (j, seen) = (j.clone(), format!("{repo}+{world}"));
            TestTask::doing(&j.clone(), "show", move |_| {
                j.add(seen.clone());
                Ok(())
            })
        }
    };
    App::new(
        "test",
        module![
            make::<String>()
                .named("repo")
                .tagged(Repo::Prod)
                .from_value("postgres".to_string()),
            make::<String>()
                .named("repo")
                .tagged(Repo::Dummy)
                .from_value("memory".to_string()),
            make::<String>()
                .named("world")
                .tagged(World::Real)
                .from_value("internet".to_string()),
            make::<String>()
                .named("world")
                .tagged(World::Mock)
                .from_value("fake".to_string()),
            make_task::<TestTask>(Descriptor::new("show"))
                .from(show)
                .annotate_arg(0, "repo")
                .annotate_arg(1, "world"),
            make_task::<TestTask>(Descriptor::new("plain"))
                .named("plain")
                .from_value(TestTask::new(j, "plain")),
        ],
    )
}

/// Upstream "override config activations from command-line": a choice of the command line
/// selects the binding, and replaces the default of the application.
#[test]
fn choices_of_the_command_line_replace_the_default_activation() {
    let j = Journal::new();
    let app = activation_app(&j);
    run(&app, &["-u", "repo:dummy", "--use=world:mock", ":show"]).ok();
    j.expect(&["task show()", "memory+fake"]);

    let j = Journal::new();
    let app = activation_app(&j).default_activation((Repo::Prod, World::Real));
    run(&app, &[":show"]).ok();
    run(&app, &["-u", "world:mock", ":show"]).ok();
    // the same choice twice is one choice
    run(&app, &["-u", "repo:dummy", "-u", "repo:dummy", ":show"]).ok();
    j.expect(&[
        "task show()",
        "postgres+internet",
        "task show()",
        "postgres+fake",
        "task show()",
        "memory+internet",
    ]);
}

#[test]
fn choices_that_cannot_be_used_are_refused() {
    let j = Journal::new();
    let app = activation_app(&j);
    let choice = |args: &[&str]| match command_line_error(&run(&app, args)) {
        CommandLineError::Choice(error) => error.clone(),
        other => panic!("{other:?}"),
    };
    for word in ["repo", "repo:", "repo-prod"] {
        assert_eq!(
            choice(&["-u", word, ":show"]),
            ChoiceError::Malformed {
                text: word.to_string()
            }
        );
    }
    // ":prod" starts a role
    let error = command_line_error(&run(&app, &["-u", ":prod", ":show"])).clone();
    assert!(matches!(
        usage_problems(&error).1,
        [UsageProblem::MissingValue { .. }]
    ));
    assert!(matches!(
        choice(&["-u", "mode:test", ":show"]),
        ChoiceError::UnknownAxis { axis, axes } if axis == "mode" && axes.len() == 2
    ));
    assert!(matches!(
        choice(&["-u", "repo:staging", ":show"]),
        ChoiceError::UnknownChoice { axis, choice } if axis.name() == "repo" && choice == "staging"
    ));
    match choice(&[
        "-u",
        "repo:prod",
        "-u",
        "world:mock",
        "-u",
        "repo:dummy",
        ":show",
    ]) {
        ChoiceError::Conflicting { conflicts } => {
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0].0.name(), "repo");
            assert_eq!(conflicts[0].1, ["prod", "dummy"]);
        }
        other => panic!("{other:?}"),
    }
    // planning decides whether an open axis matters
    match run(&app, &["-u", "repo:prod", ":show"]).failure() {
        LaunchFailure::Library(Error::Planning(error)) => {
            assert!(
                error
                    .issues
                    .iter()
                    .any(|i| i.key == DIKey::named::<String>("world"))
            );
        }
        other => panic!("{other:?}"),
    }
    j.expect(&[]);

    // a role that does not depend on the open axes runs, and the launcher says what is open
    let outcome = run(&app, &["-lf", "json", "-u", "repo:prod", ":plain"]).ok();
    let log = json_log(&outcome.log);
    let warnings: Vec<&Entry> = log.iter().filter(|e| e["level"] == "WARN").collect();
    assert_eq!(warnings.len(), 1, "{log:?}");
    assert_eq!(warnings[0]["axes"], "world:(real|mock)");
    j.expect(&["task plain()"]);
    let complete = run(
        &app,
        &[
            "-lf",
            "json",
            "-u",
            "repo:prod",
            "-u",
            "world:real",
            ":plain",
        ],
    )
    .ok();
    assert!(json_log(&complete.log).iter().all(|e| e["level"] != "WARN"));

    let none = App::new("test", module![task_role(&j, "t", &[])]);
    match command_line_error(&run(&none, &["-u", "repo:prod", ":t"])) {
        CommandLineError::Choice(ChoiceError::UnknownAxis { axes, .. }) => {
            assert!(axes.is_empty())
        }
        other => panic!("{other:?}"),
    }
}

// ---- logging ----

#[test]
fn the_launcher_logs_what_it_does_at_the_level_and_in_the_format_asked_for() {
    let j = Journal::new();
    let app = App::new(
        "shop",
        module![task_role(&j, "t", &[]), service_role(&j, "s", &[])],
    )
    .version("1.2");

    let info = run(&app, &["-lf", "json", ":t", ":s"]).ok();
    let log = json_log(&info.log);
    let info_events: Vec<(&str, &str)> = vec![
        ("INFO", "Application is about to start"),
        ("INFO", "Roles"),
        ("INFO", "Planning finished"),
        ("INFO", "Going to run tasks"),
        ("INFO", "Task is about to start"),
        ("INFO", "Task finished"),
        ("INFO", "Going to run services"),
        ("INFO", "Role is about to initialize"),
        ("INFO", "Role initialized"),
        ("INFO", "Going to shut down..."),
        ("INFO", "Role stopped"),
        ("INFO", "Application finished"),
    ];
    let got = events(&log);
    let got: Vec<(&str, &str)> = got.iter().map(|(l, m)| (&l[..], &m[..])).collect();
    assert_eq!(got, info_events);
    assert_eq!(log[0]["name"], "shop");
    assert_eq!(log[0]["version"], "1.2");
    assert_eq!(log[1]["launching"], "[t s]");
    assert_eq!(log[1]["available"], "[s t]");
    assert_eq!(log[2]["activation"], "(empty)");
    assert_eq!(log[2]["steps"], "2");
    assert!(log.iter().all(|e| e.contains_key("time")));
    assert_eq!(info.out, "");

    let tasks_only = json_log(&run(&app, &["-lf", "json", ":t"]).ok().log);
    assert!(
        events(&tasks_only)
            .iter()
            .any(|(_, m)| m == "No services to run, exiting...")
    );

    let debug = json_log(&run(&app, &["-lf", "json", "-ll", "DEBUG", ":t"]).ok().log);
    let plan = debug
        .iter()
        .find(|e| e["level"] == "DEBUG")
        .expect("the plan at the debug level");
    assert!(plan["plan"].contains("TestTask@t"), "{plan:?}");
    assert_eq!(
        run(&app, &["--log-level-root=error", ":t", ":s"]).ok().log,
        ""
    );
    assert_eq!(run(&app, &["-ll", "critical", ":t"]).ok().log, "");

    // a text line: time, level, message, fields
    let text = run(&app, &["-lf", "TEXT", ":t"]).ok().log;
    let finished = text
        .lines()
        .find(|l| l.ends_with(" task=t") && l.contains(" INFO "))
        .expect("a line with the field task=t");
    let time = finished.split(' ').next().unwrap();
    assert!(
        time.len() == "2026-12-06T12:00:00.000Z".len() && time.ends_with('Z'),
        "{time}"
    );

    let trace = json_log(&run(&app, &["-lf", "json", "-ll", "trace", ":t"]).ok().log);
    assert!(trace.len() >= 5, "{trace:?}");
}

/// The logger of the launcher is the default logger of the application; an application that
/// binds its own keeps its own.
/// Reads the fields of a line of the text log whose message is one word: the words after the
/// message, each `name=value`, where a quoted name or value may contain spaces and equals signs.
fn text_fields(line: &str) -> Vec<(String, String)> {
    const WORDS_BEFORE_FIELDS: usize = 3;
    let mut words: Vec<(Option<String>, String)> = Vec::new();
    let (mut name, mut text) = (None, String::new());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' => words.push((name.take(), std::mem::take(&mut text))),
            '=' if name.is_none() => name = Some(std::mem::take(&mut text)),
            '"' => {
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => text.push('\n'),
                            Some('r') => text.push('\r'),
                            Some(c) => text.push(c),
                            None => panic!("a quote ends in an escape: {line:?}"),
                        },
                        c => text.push(c),
                    }
                }
            }
            c => text.push(c),
        }
    }
    words.push((name, text));
    words
        .into_iter()
        .skip(WORDS_BEFORE_FIELDS)
        .map(|(name, value)| {
            (
                name.unwrap_or_else(|| panic!("not a field: {value:?}")),
                value,
            )
        })
        .collect()
}

#[test]
fn an_entry_of_the_text_log_is_one_line_with_the_fields_it_was_given() {
    let buffer = Buffer::new();
    let log = Logger::new(buffer.clone(), Level::Info, Format::Text);
    log.info("msg\nFAKE", &[("k\nFAKE", &"abc")]);
    log.info(
        "carriage\rreturn",
        &[("x y=z", &"v w"), ("a=b", &"c"), ("plain", &1)],
    );
    let contents = buffer.contents();
    let lines: Vec<&str> = contents.lines().collect();
    assert_eq!(lines.len(), 2, "{contents:?}");
    assert!(!contents.contains('\r'), "{contents:?}");
    let field = |name: &str, value: &str| (name.to_string(), value.to_string());
    assert_eq!(text_fields(lines[0]), [field("k\nFAKE", "abc")]);
    assert_eq!(
        text_fields(lines[1]),
        [
            field("x y=z", "v w"),
            field("a=b", "c"),
            field("plain", "1")
        ]
    );
}

#[test]
fn roles_log_with_the_logger_of_the_launcher_unless_they_bind_their_own() {
    let j = Journal::new();
    let logging = {
        let j = j.clone();
        move |log: &Logger| {
            let log = log.clone();
            TestTask::doing(&j, "log", move |_| {
                log.trace("finest", &[]);
                log.critical("worst", &[]);
                log.debug("fine", &[]);
                Ok(())
            })
        }
    };
    let roles = module![make_task::<TestTask>(Descriptor::new("log")).from(logging)];
    let app = App::new("test", roles.clone());
    let messages = |outcome: Outcome| -> Vec<(String, String)> {
        events(&json_log(&outcome.log))
            .into_iter()
            .filter(|(_, m)| ["finest", "worst", "fine"].contains(&m.as_str()))
            .collect()
    };
    let pair = |l: &str, m: &str| (l.to_string(), m.to_string());
    assert_eq!(
        messages(run(&app, &["-lf", "json", "-ll", "trace", ":log"]).ok()),
        [
            pair("TRACE", "finest"),
            pair("CRITICAL", "worst"),
            pair("DEBUG", "fine")
        ]
    );
    assert_eq!(
        messages(run(&app, &["-lf", "json", "-ll", "debug", ":log"]).ok()),
        [pair("CRITICAL", "worst"), pair("DEBUG", "fine")]
    );

    let own = Buffer::new();
    let app = app.with_module(module![
        roles,
        make::<Logger>().from_value(Logger::new(own.clone(), Level::Trace, Format::Json)),
    ]);
    let outcome = run(&app, &["-lf", "json", "-ll", "trace", ":log"]).ok();
    assert!(messages(outcome).is_empty());
    assert_eq!(json_log(&own.contents()).len(), 3);
}

// ---- what the launcher provides ----

struct Seen {
    args: RoleAppArgs,
    info: RolesInfo,
    activation: ActivationInfo,
    app: AppInfo,
    colors: bool,
    shutdown: bool,
}

/// Upstream "roles do have access to selected components from MainAppModule".
#[test]
fn roles_receive_what_the_launcher_provides() {
    let j = Journal::new();
    let mut global = ParserDef::new();
    let tenant = global.arg("tenant", "t", "the tenant to serve", "<name>");
    let seen: Arc<Mutex<Option<Seen>>> = Arc::new(Mutex::new(None));
    let inspect = {
        let (j, seen) = (j.clone(), Arc::clone(&seen));
        move |args: &RoleAppArgs,
              info: &RolesInfo,
              activation: &ActivationInfo,
              app: &AppInfo,
              out: &Output,
              shutdown: &ShutdownInitiator,
              _: &Interrupt| {
            *seen.lock().unwrap() = Some(Seen {
                args: args.clone(),
                info: info.clone(),
                activation: activation.clone(),
                app: app.clone(),
                colors: out.colors(),
                shutdown: shutdown.is_initiated(),
            });
            let out = out.clone();
            TestTask::doing(&j, "inspect", move |_| {
                write!(&out, "printed by the role")?;
                Ok(())
            })
        }
    };
    let app = App::new(
        "shop",
        module![
            make_task::<TestTask>(descriptor("inspect")).from(inspect),
            service_role(&j, "svc", &[]),
            make::<i32>().tagged(Repo::Prod).from_value(1),
        ],
    )
    .version("7")
    .options(&global)
    .required_role(RoleArgs {
        role: "svc".to_string(),
        ..Default::default()
    });
    let outcome = run(&app, &["--tenant=acme", ":inspect", "a", "-f"]).ok();
    assert_eq!(outcome.out, "printed by the role");
    let seen = seen.lock().unwrap().take().expect("the role was made");
    assert!(!seen.colors && !seen.shutdown);
    assert_eq!(
        seen.args
            .global_parameters
            .find_value(&tenant)
            .map(|v| v.value.as_str()),
        Some("acme")
    );
    let roles: Vec<(&str, &[String])> = seen
        .args
        .roles
        .iter()
        .map(|r| (r.role.as_str(), &r.role_parameters.free_args[..]))
        .collect();
    assert_eq!(
        roles,
        [("inspect", &["a".to_string()][..]), ("svc", &[][..])]
    );
    assert_eq!(
        seen.app,
        AppInfo {
            name: "shop".to_string(),
            version: "7".to_string()
        }
    );
    assert_eq!(seen.activation.to_string(), "repo:(prod|dummy)");
    let ids = |roles: &[drist::roles::RoleBinding]| -> Vec<(String, RoleKind)> {
        roles
            .iter()
            .map(|r| (r.descriptor.id().to_string(), r.kind))
            .collect()
    };
    let expected = vec![
        ("inspect".to_string(), RoleKind::Task),
        ("svc".to_string(), RoleKind::Service),
    ];
    assert_eq!(ids(&seen.info.available), expected);
    assert_eq!(ids(&seen.info.required), expected);
    let listing = seen.info.to_string();
    assert_eq!(listing.lines().count(), 2);
    assert!(listing.lines().all(|l| l.starts_with("[+] ")), "{listing}");

    // an option of the application that the launcher has already is a mistake of the
    // declaration
    let mut clash = ParserDef::new();
    clash.flag("u", "", "");
    match run(&app.clone().options(&clash), &[":inspect"]).failure() {
        LaunchFailure::Declaration(DeclarationError::AppOptions(errors)) => {
            assert_eq!(errors.mistakes.len(), 1)
        }
        other => panic!("{other:?}"),
    }
}

/// The position of a role is where it was declared, not a line of the library.
#[test]
fn a_role_is_defined_where_it_was_declared() {
    let j = Journal::new();
    let line = line!();
    let roles = module![
        task_role(&j, "helper", &[]), // declared inside the helper: that is its position
        make_service::<TestService>(descriptor("direct")).from_value(TestService::new(&j, "s")),
        bundled(),
    ];
    let bindings = roles.bindings();
    let direct = bindings[1].origin();
    assert!(direct.file().ends_with("roles.rs"), "{direct}");
    assert_eq!(direct.line(), line + 3);
    let helper = bindings[0].origin();
    assert!(helper.file().ends_with("common.rs"), "{helper}");
    for binding in &bindings[2..] {
        assert!(
            binding.origin().file().ends_with("bundled.rs"),
            "{}",
            binding.origin()
        );
    }
}

// ---- stopping ----

/// Launches the application on another thread, with an interrupt that the test requests.
fn start(app: &App, args: &[&str], interrupt: &Interrupt) -> (std::thread::JoinHandle<Outcome>,) {
    let (app, interrupt) = (app.clone(), interrupt.clone());
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    (std::thread::spawn(move || {
        let (out, log) = (Buffer::new(), Buffer::new());
        let result = app.run(&args, options(&out, &log).interrupt(interrupt));
        Outcome {
            out: out.contents(),
            log: log.contents(),
            result,
        }
    }),)
}

#[test]
fn services_run_until_the_interrupt_is_requested() {
    let j = Journal::new();
    let (up, started) = mpsc::channel();
    let last = TestService::new(&j, "b").starting(move || {
        up.send(()).map_err(|e| Box::new(e) as BoxError)?;
        Ok(())
    });
    let app = App::new(
        "test",
        module![
            resource(&j, "db", &[]),
            service_role(&j, "a", &["db"]),
            make_service::<TestService>(descriptor("b"))
                .named("b")
                .from_value(last),
        ],
    );
    let interrupt = Interrupt::new();
    let (launch,) = start(&app, &["-lf", "json", ":a", ":b"], &interrupt);
    started.recv().expect("the services start");
    // the launcher waits: nothing stops until the interrupt is requested
    j.expect(&["open db", "start a()", "start b()"]);
    assert!(!launch.is_finished());
    interrupt.request();
    let outcome = launch.join().expect("the launch ends").ok();
    j.expect(&[
        "open db",
        "start a()",
        "start b()",
        "stop b",
        "stop a",
        "close db",
    ]);
    let log = events(&json_log(&outcome.log));
    let waiting = log
        .iter()
        .position(|(_, m)| m == "Waiting for termination...")
        .expect("the launcher said it waits");
    assert_eq!(log[waiting + 1].0, "WARN");
}

/// Upstream "Roles have access to AppShutdownInitiator": a component ends the application.
#[test]
fn a_component_ends_the_application_through_the_shutdown_initiator() {
    for fails in [false, true] {
        let j = Journal::new();
        let self_stopping = {
            let j = j.clone();
            move |shutdown: &ShutdownInitiator| {
                let shutdown = shutdown.clone();
                TestService::new(&j, "s").starting(move || {
                    let shutdown = shutdown.clone();
                    std::thread::spawn(move || {
                        if fails {
                            shutdown.fail(Boom);
                        } else {
                            shutdown.initiate();
                        }
                        // only the first call counts
                        shutdown.fail("a second cause");
                    });
                    Ok(())
                })
            }
        };
        let app = App::new(
            "test",
            module![make_service::<TestService>(descriptor("s")).from(self_stopping)],
        )
        .required_role(RoleArgs {
            role: "s".to_string(),
            ..Default::default()
        });
        let (launch,) = start(&app, &["-lf", "json"], &Interrupt::new());
        let outcome = launch.join().expect("the launch ends");
        if fails {
            assert!(matches!(
                outcome.failure(),
                LaunchFailure::Shutdown { cause } if is_boom(cause)
            ));
        } else {
            let outcome = outcome.ok();
            let log = events(&json_log(&outcome.log));
            let waiting = log
                .iter()
                .position(|(_, m)| m == "Waiting for termination...")
                .expect("the launcher waited");
            assert_eq!(log[waiting + 1].0, "INFO");
        }
        j.expect(&["start s()", "stop s"]);
    }

    // asked for by a task: the next task still runs and the services still start; they are
    // stopped at once
    let j = Journal::new();
    let asking = {
        let j = j.clone();
        move |shutdown: &ShutdownInitiator| {
            let shutdown = shutdown.clone();
            TestTask::doing(&j, "t", move |_| {
                shutdown.initiate();
                Ok(())
            })
        }
    };
    let app = App::new(
        "test",
        module![
            make_task::<TestTask>(descriptor("t")).from(asking),
            task_role(&j, "u", &[]),
            service_role(&j, "s", &[]),
        ],
    );
    let (launch,) = start(&app, &[":s", ":t", ":u"], &Interrupt::new());
    launch.join().expect("the launch ends").ok();
    j.expect(&["task t()", "task u()", "start s()", "stop s"]);

    // asked for by a service that starts: the next service still starts
    let j = Journal::new();
    let asking = {
        let j = j.clone();
        move |shutdown: &ShutdownInitiator| {
            let shutdown = shutdown.clone();
            TestService::new(&j, "a").starting(move || {
                shutdown.initiate();
                Ok(())
            })
        }
    };
    let app = App::new(
        "test",
        module![
            make_service::<TestService>(descriptor("a"))
                .named("a")
                .from(asking),
            service_role(&j, "b", &[]),
        ],
    );
    let (launch,) = start(&app, &[":a", ":b"], &Interrupt::new());
    launch.join().expect("the launch ends").ok();
    j.expect(&["start a()", "start b()", "stop b", "stop a"]);

    // with a cause and no services, the cause is the result
    let failing = {
        let j = j.clone();
        move |shutdown: &ShutdownInitiator| {
            let shutdown = shutdown.clone();
            TestTask::doing(&j, "t", move |_| {
                shutdown.fail(Boom);
                Ok(())
            })
        }
    };
    let app = App::new(
        "test",
        module![make_task::<TestTask>(descriptor("t")).from(failing)],
    );
    let outcome = run(&app, &[":t"]);
    assert!(matches!(outcome.failure(), LaunchFailure::Shutdown { cause } if is_boom(cause)));
}

/// A cause of failure whose destructor initiates the shutdown again, and reports that it began
/// and that it ended.
#[derive(Debug)]
struct Reentrant {
    shutdown: ShutdownInitiator,
    began: mpsc::Sender<()>,
    ended: mpsc::Sender<()>,
}

impl std::fmt::Display for Reentrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a worker failed")
    }
}

impl std::error::Error for Reentrant {}

impl Drop for Reentrant {
    fn drop(&mut self) {
        let _ = self.began.send(());
        self.shutdown.initiate();
        let _ = self.ended.send(());
    }
}

#[test]
fn concurrent_calls_of_fail_count_once_and_drop_the_other_cause_outside_the_lock() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const LAUNCHES: usize = 2000;
    // two threads call fail at once in every launch; each cause is dropped once, the one that
    // did not count at the call, the other with the error of the launch
    const DROPS_PER_LAUNCH: usize = 2;
    const CALLERS: usize = 2;
    let deadline = std::time::Duration::from_secs(10);
    type Call = (ShutdownInitiator, Reentrant, Arc<AtomicUsize>);
    let race = |(shutdown, cause, gate): Call| {
        gate.fetch_add(1, Ordering::SeqCst);
        while gate.load(Ordering::SeqCst) < CALLERS {
            std::hint::spin_loop();
        }
        shutdown.fail(cause);
    };
    let (began, entered) = mpsc::channel();
    let (ended, left) = mpsc::channel();
    let (calls, other_calls) = mpsc::channel::<Call>();
    std::thread::spawn(move || {
        for call in other_calls {
            race(call);
        }
    });
    let (outcomes, results) = mpsc::channel();
    std::thread::spawn(move || {
        let app = App::new(
            "test",
            module![make_task::<TestTask>(descriptor("t")).from(
                move |shutdown: &ShutdownInitiator| {
                    let gate = Arc::new(AtomicUsize::new(0));
                    let call = || {
                        let cause = Reentrant {
                            shutdown: shutdown.clone(),
                            began: began.clone(),
                            ended: ended.clone(),
                        };
                        (shutdown.clone(), cause, Arc::clone(&gate))
                    };
                    calls.send(call()).expect("the other caller waits");
                    race(call());
                    TestTask::new(&Journal::new(), "t")
                }
            )],
        );
        for _ in 0..LAUNCHES {
            let counted = matches!(
                run(&app, &[":t"]).failures(),
                [LaunchFailure::Shutdown { cause }] if cause.downcast_ref::<Reentrant>().is_some()
            );
            outcomes.send(counted).expect("the test waits");
        }
    });
    for launch in 0..LAUNCHES {
        for drop in 0..DROPS_PER_LAUNCH {
            entered
                .recv_timeout(deadline)
                .unwrap_or_else(|_| panic!("launch {launch}: cause {drop} was never dropped"));
            assert_eq!(
                left.recv_timeout(deadline),
                Ok(()),
                "launch {launch}: the destructor of cause {drop} blocked in initiate"
            );
        }
        assert_eq!(results.recv_timeout(deadline), Ok(true), "launch {launch}");
    }
}

#[test]
fn every_caller_of_initiate_sees_the_application_initiated_when_it_returns() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    const LAUNCHES: usize = 2000;
    const CALLERS: usize = 2;
    type Call = (ShutdownInitiator, Arc<AtomicUsize>);
    let race = |(shutdown, gate): Call| {
        gate.fetch_add(1, Ordering::SeqCst);
        while gate.load(Ordering::SeqCst) < CALLERS {
            std::hint::spin_loop();
        }
        shutdown.initiate();
        shutdown.is_initiated()
    };
    let (calls, other_calls) = mpsc::channel::<Call>();
    let (seen, sightings) = mpsc::channel();
    let other_seen = seen.clone();
    std::thread::spawn(move || {
        for call in other_calls {
            other_seen.send(race(call)).expect("the test waits");
        }
    });
    let app = App::new(
        "test",
        module![make_task::<TestTask>(descriptor("t")).from(
            move |shutdown: &ShutdownInitiator| {
                let gate = Arc::new(AtomicUsize::new(0));
                calls
                    .send((shutdown.clone(), Arc::clone(&gate)))
                    .expect("the other caller waits");
                seen.send(race((shutdown.clone(), gate)))
                    .expect("the test waits");
                TestTask::new(&Journal::new(), "t")
            }
        )],
    );
    for launch in 0..LAUNCHES {
        run(&app, &[":t"]).ok();
        for caller in 0..CALLERS {
            assert_eq!(
                sightings.recv(),
                Ok(true),
                "launch {launch}, caller {caller}"
            );
        }
    }
}

#[test]
fn the_cause_given_to_fail_comes_last_whenever_it_was_given() {
    // a task that calls fail and then fails
    let app = App::new(
        "test",
        module![
            make_task::<TestTask>(descriptor("t")).from(|shutdown: &ShutdownInitiator| {
                let shutdown = shutdown.clone();
                TestTask::doing(&Journal::new(), "t", move |_| {
                    shutdown.fail(Boom);
                    Err("the task failed".into())
                })
            })
        ],
    );
    assert!(matches!(
        run(&app, &[":t"]).failures(),
        [LaunchFailure::TaskFailed { .. }, LaunchFailure::Shutdown { cause }] if is_boom(cause)
    ));

    // a stop that calls fail
    let app = App::new(
        "test",
        module![make_service::<TestService>(descriptor("s")).from(
            |shutdown: &ShutdownInitiator| {
                let shutdown = shutdown.clone();
                TestService::new(&Journal::new(), "s").stopping(move || {
                    shutdown.fail(Boom);
                    Ok(())
                })
            }
        )],
    );
    assert!(matches!(
        run(&app, &[":s"]).failure(),
        LaunchFailure::Shutdown { cause } if is_boom(cause)
    ));

    // a service that calls fail and then fails to start
    let app = App::new(
        "test",
        module![make_service::<TestService>(descriptor("s")).from(
            |shutdown: &ShutdownInitiator| {
                let shutdown = shutdown.clone();
                TestService::new(&Journal::new(), "s").starting(move || {
                    shutdown.fail(Boom);
                    Err("the service failed to start".into())
                })
            }
        )],
    );
    assert!(matches!(
        run(&app, &[":s"]).failures(),
        [LaunchFailure::ServiceStartFailed { .. }, LaunchFailure::Shutdown { cause }] if is_boom(cause)
    ));

    // a constructor that calls fail and then fails
    let app = App::new(
        "test",
        module![
            make::<i32>().from(|shutdown: &ShutdownInitiator| -> Result<i32, BoxError> {
                shutdown.fail(Boom);
                Err("the constructor failed".into())
            }),
            task_role(&Journal::new(), "t", &[]).add_dependency::<i32>(),
        ],
    );
    assert!(matches!(
        run(&app, &[":t"]).failures(),
        [LaunchFailure::Library(Error::Provisioning(_)), LaunchFailure::Shutdown { cause }] if is_boom(cause)
    ));
}

#[test]
fn an_interrupt_before_the_work_is_done_stops_the_launch() {
    // requested while a task runs: the next task does not start, and that is a failure
    let j = Journal::new();
    let interrupt = Interrupt::new();
    let first = {
        let interrupt = interrupt.clone();
        TestTask::doing(&j, "first", move |_| {
            interrupt.request();
            Ok(())
        })
    };
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            make_task::<TestTask>(descriptor("first"))
                .named("first")
                .from_value(first)
                .add_dependency_named::<String>("r"),
            task_role(&j, "second", &[]),
            service_role(&j, "svc", &[]),
        ],
    );
    let (launch,) = start(&app, &[":first", ":second", ":svc"], &interrupt);
    let outcome = launch.join().expect("the launch ends");
    assert!(matches!(outcome.failure(), LaunchFailure::Interrupted { role } if role == "second"));
    j.expect(&["open r", "task first()", "close r"]);

    // requested while the services start: the rest does not start, what runs is stopped, and
    // that is the normal end
    let j = Journal::new();
    let interrupt = Interrupt::new();
    let stopper = {
        let interrupt = interrupt.clone();
        TestService::new(&j, "s1").starting(move || {
            interrupt.request();
            Ok(())
        })
    };
    let app = App::new(
        "test",
        module![
            make_service::<TestService>(descriptor("s1"))
                .named("s1")
                .from_value(stopper),
            service_role(&j, "s2", &[]),
        ],
    );
    let (launch,) = start(&app, &[":s1", ":s2"], &interrupt);
    launch.join().expect("the launch ends").ok();
    j.expect(&["start s1()", "stop s1"]);

    // requested already: nothing is constructed
    let j = Journal::new();
    let app = App::new(
        "test",
        module![resource(&j, "r", &[]), task_role(&j, "t", &["r"])],
    );
    let (launch,) = start(&app, &[":t"], &interrupt);
    let outcome = launch.join().expect("the launch ends");
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::InterruptedBeforeConstruction
    ));
    j.expect(&[]);
}

// ---- failures ----

fn failing_task(j: &Journal, id: &str) -> drist::Bound<TestTask> {
    make_task::<TestTask>(descriptor(id))
        .named(id)
        .from_value(TestTask::doing(j, id, |_| Err(boom())))
}

fn service(j: &Journal, id: &str, service: TestService) -> drist::Bound<TestService> {
    let _ = j;
    make_service::<TestService>(descriptor(id))
        .named(id)
        .from_value(service)
}

#[test]
fn a_failure_stops_what_runs_and_releases_what_was_acquired() {
    // a task fails: later tasks and the services do not start, what was acquired is released
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            task_role(&j, "t1", &["r"]),
            failing_task(&j, "bad"),
            task_role(&j, "t3", &[]),
            service_role(&j, "s", &[]),
        ],
    );
    let outcome = run(&app, &[":t1", ":bad", ":t3", ":s"]);
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::TaskFailed { role, cause } if role == "bad" && is_boom(cause)
    ));
    j.expect(&["open r", "task t1()", "task bad()", "close r"]);

    // a service fails to start: those that run are stopped, in reverse
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            service_role(&j, "s1", &["r"]),
            service_role(&j, "s2", &[]),
            service(
                &j,
                "bad",
                TestService::new(&j, "bad").starting(|| Err(boom()))
            ),
            service_role(&j, "s4", &[]),
        ],
    );
    let outcome = run(&app, &[":s1", ":s2", ":bad", ":s4"]);
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::ServiceStartFailed { role, cause } if role == "bad" && is_boom(cause)
    ));
    j.expect(&[
        "open r",
        "start s1()",
        "start s2()",
        "start bad()",
        "stop s2",
        "stop s1",
        "close r",
    ]);

    // a service fails to stop: the others are stopped all the same, and every failure is
    // reported
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            service(
                &j,
                "s1",
                TestService::new(&j, "s1").stopping(|| Err(boom()))
            ),
            service_role(&j, "s2", &["r"]),
            service(
                &j,
                "s3",
                TestService::new(&j, "s3").stopping(|| panic!("oops"))
            ),
        ],
    );
    let outcome = run(&app, &["-lf", "json", ":s1", ":s2", ":s3"]);
    match outcome.failures() {
        [
            LaunchFailure::ServiceStopFailed {
                role: first,
                cause: panicked,
            },
            LaunchFailure::ServiceStopFailed {
                role: second,
                cause: failed,
            },
        ] => {
            assert_eq!((first.as_str(), second.as_str()), ("s3", "s1"));
            assert_eq!(panic_message(panicked), Some("oops"));
            assert!(is_boom(failed));
        }
        other => panic!("{other:?}"),
    }
    j.expect(&[
        "open r",
        "start s1()",
        "start s2()",
        "start s3()",
        "stop s3",
        "stop s2",
        "stop s1",
        "close r",
    ]);
    // the log tells which services stopped and which did not
    let stops: Vec<(String, String, String)> = json_log(&outcome.log)
        .into_iter()
        .filter(|e| {
            e.contains_key("role") && e["msg"].starts_with("Role") && e["level"] != "INFO"
                || e["msg"] == "Role stopped"
        })
        .map(|e| {
            (
                e["level"].clone(),
                e["role"].clone(),
                e.get("error").cloned().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        stops,
        [
            (
                "ERROR".to_string(),
                "s3".to_string(),
                "panic: oops".to_string()
            ),
            ("INFO".to_string(), "s2".to_string(), String::new()),
            ("ERROR".to_string(), "s1".to_string(), "boom".to_string()),
        ]
    );

    // a role panics when it runs or starts
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            make_task::<TestTask>(descriptor("t"))
                .named("t")
                .from_value(TestTask::doing(&j, "t", |_| panic!("in a task")))
                .add_dependency_named::<String>("r"),
            service_role(&j, "s1", &[]),
            service(
                &j,
                "s2",
                TestService::new(&j, "s2").starting(|| panic!("oops"))
            ),
        ],
    );
    let outcome = run(&app, &[":t"]);
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::TaskFailed { role, cause } if role == "t" && panic_message(cause) == Some("in a task")
    ));
    let outcome = run(&app, &[":s1", ":s2"]);
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::ServiceStartFailed { role, cause } if role == "s2" && panic_message(cause) == Some("oops")
    ));
    j.expect(&[
        "open r",
        "task t()",
        "close r",
        "start s1()",
        "start s2()",
        "stop s1",
    ]);

    // a service that has nothing to stop
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            make_service::<NothingToStop>(descriptor("n")).from_value(NothingToStop(j.clone())),
            service_role(&j, "s", &[]),
        ],
    );
    run(&app, &[":s", ":n"]).ok();
    j.expect(&["start s()", "start n", "stop s"]);
}

#[test]
fn a_release_that_fails_is_reported_with_what_else_failed() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            make::<String>()
                .named("leaky")
                .from_resource(|| "leaky".to_string(), |_: &String| Err(boom())),
            task_role(&j, "ok", &["leaky"]),
            failing_task(&j, "bad"),
        ],
    );
    let release_failed = |failure: &LaunchFailure| match failure {
        LaunchFailure::Library(Error::Release(errors)) => {
            errors.0.len() == 1
                && matches!(&errors.0[0].failure, ReleaseFailure::Failed(cause) if is_boom(cause))
        }
        _ => false,
    };
    assert!(release_failed(run(&app, &[":ok"]).failure()));
    match run(&app, &[":ok", ":bad"]).failures() {
        [LaunchFailure::TaskFailed { role, .. }, released] => {
            assert_eq!(role, "bad");
            assert!(release_failed(released));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_constructor_that_fails_and_a_plan_that_cannot_be_made_are_errors_of_the_library() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            make::<i32>()
                .from(|| -> Result<i32, BoxError> { Err(boom()) })
                .add_dependency_named::<String>("r"),
            make_task::<TestTask>(descriptor("needs-int"))
                .named("needs-int")
                .from_value(TestTask::new(&j, "needs-int"))
                .add_dependency::<i32>(),
            make_task::<TestTask>(descriptor("needs-nothing-bound"))
                .named("needs-nothing-bound")
                .from_value(TestTask::new(&j, "x"))
                .add_dependency::<bool>(),
        ],
    );
    match run(&app, &[":needs-int"]).failure() {
        LaunchFailure::Library(Error::Provisioning(error)) => {
            assert!(matches!(
                &error.failure,
                ProvisioningFailure::Constructor { key, cause, .. } if *key == DIKey::of::<i32>() && is_boom(cause)
            ));
        }
        other => panic!("{other:?}"),
    }
    j.expect(&["open r", "close r"]);
    match run(&app, &[":needs-nothing-bound"]).failure() {
        LaunchFailure::Library(Error::Planning(error)) => {
            assert!(
                error
                    .issues
                    .iter()
                    .any(|i| i.kind == IssueKind::MissingBinding && i.key == DIKey::of::<bool>())
            );
        }
        other => panic!("{other:?}"),
    }
    j.expect(&["open r", "close r"]);
}

// ---- bundled roles ----

/// Upstream "run every custom task exactly once with shared arguments via all-tasks" and "start
/// and stop every custom service exactly once with shared arguments via all-roles".
#[test]
fn all_tasks_and_all_roles_run_every_role_of_the_application() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            bundled(),
            task_role(&j, "run-all-task-a", &[]),
            service_role(&j, "run-all-service-a", &[]),
            task_role(&j, "run-all-task-b", &[]),
            service_role(&j, "run-all-service-b", &[]),
        ],
    );
    run(&app, &[":all-tasks", "x", "y"]).ok();
    j.expect(&["task run-all-task-a(x,y)", "task run-all-task-b(x,y)"]);

    j.clear();
    run(&app, &[":all-roles", "x"]).ok();
    j.expect(&[
        "start run-all-service-a(x)",
        "start run-all-service-b(x)",
        "stop run-all-service-b",
        "stop run-all-service-a",
    ]);

    // a service without a stop among them
    let quiet = App::new(
        "test",
        module![
            bundled(),
            service_role(&j, "s", &[]),
            make_service::<NothingToStop>(descriptor("n")).from_value(NothingToStop(j.clone())),
        ],
    );
    j.clear();
    run(&quiet, &[":all-roles"]).ok();
    j.expect(&["start s()", "start n", "stop s"]);

    // both, and a role that is named as well runs twice
    j.clear();
    run(
        &app,
        &[
            ":all-roles",
            ":run-all-task-b",
            "own",
            ":all-tasks",
            "shared",
        ],
    )
    .ok();
    j.expect(&[
        "task run-all-task-b(own)",
        "task run-all-task-a(shared)",
        "task run-all-task-b(shared)",
        "start run-all-service-a()",
        "start run-all-service-b()",
        "stop run-all-service-b",
        "stop run-all-service-a",
    ]);

    // options are not passed on: the bundled roles declare none
    let error = command_line_error(&run(&app, &[":all-tasks", "-f"])).clone();
    assert_eq!(usage_problems(&error).0, Some("all-tasks"));
}

fn run_all_failures(cause: &BoxError) -> &[RunAllFailure] {
    &cause
        .downcast_ref::<RunAllError>()
        .expect("the error of a bundled role")
        .failures
}

#[test]
fn all_tasks_follows_the_activation_and_stops_at_a_failure() {
    // a role with several conditional bindings runs once; a role that does not exist under the
    // activation is left out
    let j = Journal::new();
    let d = descriptor("variants");
    let app = App::new(
        "test",
        module![
            bundled(),
            make_task::<TestTask>(d.clone())
                .named("v")
                .from_value(TestTask::new(&j, "default")),
            make_task::<TestTask>(d)
                .named("v")
                .tagged(Repo::Prod)
                .from_value(TestTask::new(&j, "prod")),
            make_task::<TestTask>(descriptor("dummy-only"))
                .named("d")
                .tagged(Repo::Dummy)
                .from_value(TestTask::new(&j, "dummy-only")),
            task_role(&j, "plain", &[]),
        ],
    );
    run(&app, &["-u", "repo:prod", ":all-tasks"]).ok();
    j.expect(&["task prod()", "task plain()"]);
    j.clear();
    run(&app, &["-u", "repo:dummy", ":all-tasks"]).ok();
    j.expect(&["task default()", "task dummy-only()", "task plain()"]);
    // with the axis open it cannot be said which roles there are
    assert!(matches!(
        run(&app, &[":all-tasks"]).failure(),
        LaunchFailure::Library(Error::Planning(_))
    ));

    // a task of the lot fails: the rest does not run
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            bundled(),
            task_role(&j, "a", &[]),
            failing_task(&j, "b"),
            task_role(&j, "c", &[]),
        ],
    );
    match run(&app, &[":all-tasks"]).failure() {
        LaunchFailure::TaskFailed { role, cause } => {
            assert_eq!(role, "all-tasks");
            assert!(matches!(
                run_all_failures(cause),
                [RunAllFailure::TaskFailed { role, cause }] if role == "b" && is_boom(cause)
            ));
        }
        other => panic!("{other:?}"),
    }
    j.expect(&["task a()", "task b()"]);

    // a service of the lot fails to start: those that run are stopped; one fails to stop:
    // reported
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            bundled(),
            service_role(&j, "a", &[]),
            service(
                &j,
                "b",
                TestService::new(&j, "b").stopping(|| Err("stuck".into()))
            ),
            service(&j, "c", TestService::new(&j, "c").starting(|| Err(boom()))),
            service_role(&j, "d", &[]),
        ],
    );
    match run(&app, &[":all-roles"]).failure() {
        LaunchFailure::ServiceStartFailed { role, cause } => {
            assert_eq!(role, "all-roles");
            match run_all_failures(cause) {
                [
                    RunAllFailure::ServiceStartFailed { role: c, cause },
                    RunAllFailure::ServiceStopFailed { role: b, .. },
                ] => {
                    assert_eq!((c.as_str(), b.as_str()), ("c", "b"));
                    assert!(is_boom(cause));
                }
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
    j.expect(&["start a()", "start b()", "start c()", "stop b", "stop a"]);
}

#[test]
fn help_prints_the_options_the_roles_and_the_axes() {
    let j = Journal::new();
    let mut global = ParserDef::new();
    global.arg("tenant", "t", "the tenant to serve", "<name>");
    let app = App::new(
        "shop",
        module![
            bundled(),
            task_role(&j, "seed", &[]),
            make_service::<TestService>(
                Descriptor::new("api")
                    .doc("serve the API")
                    .notes("Notes:\n\n  * listens on all interfaces by default")
            )
            .named("api")
            .from_value(TestService::new(&j, "api")),
            make::<i32>()
                .tagged((Repo::Prod, World::Mock))
                .from_value(1),
        ],
    )
    .version("1.2")
    .options(&global);
    let outcome = run(&app, &[":help"]).ok();
    let want = "shop 1.2

General commandline format:

  * shop [launcher options] [:role-name [role options] -- <role-args>]

  Options:
  
    -ll {trace|debug|info|warn|error|critical}, --log-level-root={trace|debug|info|warn|error|critical}
        root log level
    
    -lf {text|json}, --log-format={text|json}
        log format
    
    -u <axis>:<choice>, --use=<axis>:<choice>
        activate a choice on functionality axis
    
    -t <name>, --tenant=<name>
        the tenant to serve

Notes:

  * Example:

    shop :help :my-role -- my-role-arg :role2

Available functionality choices:

  - repo: prod, dummy
  - world: real, mock

:all-roles <args>

  run all services of the application (but not the bundled ones), each with these arguments

:all-tasks <args>

  run all tasks of the application (but not the bundled ones), each with these arguments

:api

  serve the API

  Notes:
  
    * listens on all interfaces by default

:help

  show commandline help

:seed [options] <args>

  the role seed

  Options:
  
    -p <n>, --port=<n>
        the port
    
    -f, -force
        do it anyway

";
    assert_eq!(outcome.out, want);
    j.expect(&[]);

    // an application without a name, axes or options of its own
    let bare = App::new("", module![bundled()]);
    let outcome = run(&bare, &[":help"]).ok();
    assert!(
        outcome.out.starts_with(
            "role application launcher\n\nGeneral commandline format:\n\n  * launcher [launcher options]"
        ),
        "{}",
        outcome.out
    );
    assert!(!outcome.out.contains("Available functionality choices"));
}

/// The bundled roles are not roles of the application, and they are there only when included.
#[test]
fn the_bundled_roles_are_there_only_when_included() {
    let j = Journal::new();
    let app = App::new("test", module![task_role(&j, "t", &[])]);
    assert_eq!(
        command_line_error(&run(&app, &[":help"])),
        &CommandLineError::UnknownRoles {
            roles: vec!["help".to_string()]
        }
    );

    let info = Arc::new(Mutex::new(RolesInfo::default()));
    let with_info = {
        let (j, info) = (j.clone(), Arc::clone(&info));
        move |roles: &RolesInfo| {
            *info.lock().unwrap() = roles.clone();
            TestTask::new(&j, "i")
        }
    };
    let app = App::new(
        "test",
        module![
            bundled(),
            make_task::<TestTask>(descriptor("i")).from(with_info)
        ],
    );
    run(&app, &[":i"]).ok();
    let info = info.lock().unwrap();
    let bundled: Vec<&str> = info
        .available
        .iter()
        .filter(|r| r.bundled)
        .map(|r| r.descriptor.id())
        .collect();
    assert_eq!(bundled, ["all-roles", "all-tasks", "help"]);
    assert_eq!(info.available.len(), 4);
}

/// A test replaces a role as it replaces any binding; declared as a role again, it stays one.
#[test]
fn an_override_replaces_a_role_and_keeps_it_a_role_only_when_declared_as_one() {
    let j = Journal::new();
    let base = module![task_role(&j, "t", &[]), service_role(&j, "s", &[])];
    let fake = || TestTask::new(&j, "fake");
    let app = App::new(
        "test",
        base.overridden_by(module![
            make_task::<TestTask>(descriptor("t"))
                .named("t")
                .from_value(fake())
        ]),
    );
    run(&app, &[":t"]).ok();
    j.expect(&["task fake()"]);

    // replaced by a plain binding, the component is no longer a role
    let app = app
        .with_module(base.overridden_by(module![make::<TestTask>().named("t").from_value(fake())]));
    assert_eq!(
        command_line_error(&run(&app, &[":t"])),
        &CommandLineError::UnknownRoles {
            roles: vec!["t".to_string()]
        }
    );
}

/// Running an application does not change it: the same value runs again, also at the same time.
#[test]
fn an_app_is_a_value_that_runs_on_several_threads_at_once() {
    let count: Arc<Mutex<std::collections::BTreeMap<String, usize>>> = Arc::default();
    let counting = {
        let count = Arc::clone(&count);
        move |args: &RoleAppArgs| {
            let (count, roles) = (Arc::clone(&count), args.roles.len());
            TestTask::doing(&Journal::new(), "c", move |a| {
                *count
                    .lock()
                    .unwrap()
                    .entry(format!("{}/{roles}", a.free_args.join("")))
                    .or_default() += 1;
                Ok(())
            })
        }
    };
    let app = App::new(
        "test",
        module![make_task::<TestTask>(descriptor("c")).from(counting)],
    );
    let threads: Vec<_> = (0..16)
        .map(|i| {
            let app = app.clone();
            std::thread::spawn(move || {
                let arg = (i % 4).to_string();
                app.run(
                    &[":c", arg.as_str()],
                    RunOptions::new()
                        .output(std::io::sink())
                        .log(std::io::sink()),
                )
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("a launch").expect("it succeeds");
    }
    let count = count.lock().unwrap();
    let want: std::collections::BTreeMap<String, usize> =
        (0..4).map(|i| (format!("{i}/1"), 4)).collect();
    assert_eq!(*count, want);
}

// ---- the examples of Gore ----

struct Database {
    name: String,
}

struct Migrate {
    db: String,
    out: Output,
}

impl drist::roles::Task for Migrate {
    fn run(&self, args: &drist::cli::EntrypointArgs) -> Result<(), BoxError> {
        writeln!(
            &self.out,
            "migrate {} to version {}",
            self.db,
            args.free_args.join(" ")
        )?;
        Ok(())
    }
}

struct Api {
    db: String,
    out: Output,
    listen: drist::cli::ArgDef,
}

impl drist::roles::Service for Api {
    fn start(&self, args: &drist::cli::EntrypointArgs) -> Result<drist::roles::Stop, BoxError> {
        let address = args
            .find_value(&self.listen)
            .map(|v| v.value.clone())
            .unwrap_or_default();
        writeln!(&self.out, "serve {} on {address}", self.db)?;
        let out = self.out.clone();
        Ok(drist::roles::Stop::new(move || {
            writeln!(&out, "stop serving")
        }))
    }
}

/// One launch runs the roles that its command line names.
#[test]
fn the_example_of_two_roles_that_share_a_resource() {
    let mut api_options = ParserDef::new();
    let listen = api_options.arg("listen", "l", "the address to listen on", "<host:port>");
    let shop = App::new(
        "shop",
        module![
            make_task::<Migrate>(
                Descriptor::new("migrate")
                    .doc("bring the schema to a version")
                    .free_args()
            )
            .from(|db: &Database, out: &Output| Migrate {
                db: db.name.clone(),
                out: out.clone()
            }),
            make_service::<Api>(
                Descriptor::new("api")
                    .doc("serve the API")
                    .options(&api_options)
            )
            .from(move |db: &Database, out: &Output| Api {
                db: db.name.clone(),
                out: out.clone(),
                listen: listen.clone()
            }),
            make::<Database>().tagged(Repo::Prod).from_resource(
                |out: &Output| {
                    let _ = writeln!(&*out, "connect to postgres");
                    Database {
                        name: "postgres".to_string(),
                    }
                },
                |_: &Database| {},
            ),
            make::<Database>().tagged(Repo::Dummy).from_value(Database {
                name: "memory".to_string()
            }),
            bundled(),
        ],
    )
    .default_activation(Repo::Dummy);
    let outcome = run(
        &shop,
        &[
            "-u",
            "repo:prod",
            ":migrate",
            "42",
            ":api",
            "--listen=:8080",
        ],
    )
    .ok();
    assert_eq!(
        outcome.out,
        "connect to postgres\nmigrate postgres to version 42\nserve postgres on :8080\nstop serving\n"
    );
    let outcome = run(&shop, &[":migrate", "7"]).ok();
    assert_eq!(outcome.out, "migrate memory to version 7\n");
    assert!(shop.check(&drist::roles::CheckConfig::new()).ok());
}

/// A component ends the application through the ShutdownInitiator: the launcher waits until
/// the worker says it is done.
#[test]
fn the_example_of_a_worker_that_ends_the_application() {
    struct Worker {
        shutdown: ShutdownInitiator,
        out: Output,
    }
    impl drist::roles::Service for Worker {
        fn start(&self, _: &drist::cli::EntrypointArgs) -> Result<drist::roles::Stop, BoxError> {
            let (shutdown, out) = (self.shutdown.clone(), self.out.clone());
            let worker = std::thread::spawn(move || {
                let _ = writeln!(&out, "work");
                shutdown.initiate();
            });
            let out = self.out.clone();
            Ok(drist::roles::Stop::new(move || {
                worker.join().map_err(|_| "the worker panicked")?;
                writeln!(&out, "stop")?;
                Ok::<(), BoxError>(())
            }))
        }
    }
    let app = App::new(
        "",
        module![make_service::<Worker>(Descriptor::new("worker")).from(
            |shutdown: &ShutdownInitiator, out: &Output| Worker {
                shutdown: shutdown.clone(),
                out: out.clone()
            }
        )],
    );
    let (out, log) = (Buffer::new(), Buffer::new());
    app.run(&[":worker"], options(&out, &log))
        .expect("the worker ends the application");
    assert_eq!(out.contents(), "work\nstop\n");
}
