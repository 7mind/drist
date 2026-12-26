//! The wiring check of a role application.

#[path = "roles/common.rs"]
mod common;

use drist::cli::ParserDef;
use drist::roles::{App, CheckConfig, Descriptor, bundled, make_task};
use drist::{DIKey, Error, IssueKind, Verify, make, module};

use common::*;

/// An application with a defect that shows only with the production repository: nothing binds
/// the DSN.
fn checked_app(j: &Journal) -> App {
    let repository = {
        let j = j.clone();
        move |dsn: &String| {
            j.add("constructed the repository");
            format!("postgres at {dsn}")
        }
    };
    App::new(
        "checked",
        module![
            bundled(),
            make::<String>()
                .named("repo")
                .tagged(Repo::Prod)
                .from(repository)
                .annotate_arg(0, "dsn"),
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
            service_role(j, "api", &["repo"]),
            task_role(j, "report", &["world"]),
            task_role(j, "plain", &[]),
        ],
    )
}

fn string(name: &str) -> DIKey {
    DIKey::named::<String>(name)
}

/// The counterpart of upstream PlanCheck: every role under every activation, without running
/// anything.
#[test]
fn the_check_finds_the_activation_under_which_a_role_cannot_be_made() {
    let j = Journal::new();
    let app = checked_app(&j);

    let report = app.check(&CheckConfig::new());
    assert!(!report.ok() && report.invalid.is_empty(), "{report}");
    assert_eq!(report.failures.len(), 1, "{report}");
    let failure = &report.failures[0];
    assert_eq!(failure.issue.kind, IssueKind::MissingBinding);
    assert_eq!(failure.issue.key, string("dsn"));
    assert_eq!(failure.under.to_string(), "repo:prod");
    // the path starts at a role: at the service, or at the set of all services that :all-roles
    // needs
    let path = &failure.issue.path;
    assert!(path.len() >= 3, "{path:?}");
    assert_eq!(&path[path.len() - 2..], &[string("repo"), string("dsn")]);
    assert!(matches!(report.into_result(), Err(Error::Verification(_))));

    for (what, config) in [
        (
            "the defective choice excluded",
            CheckConfig::new().exclude_activations("repo:prod"),
        ),
        (
            "with empty parts and spaces",
            CheckConfig::new().exclude_activations(" | repo:prod |  | world:mock repo:dummy | "),
        ),
        (
            "only roles without the defect",
            CheckConfig::new().roles("report plain help"),
        ),
        (
            "role names with their colons",
            CheckConfig::new().roles(":report :plain"),
        ),
        (
            "all roles but the defective ones",
            CheckConfig::new().roles("* -api -all-roles"),
        ),
        (
            "the DSN comes from outside",
            CheckConfig::new().verify(Verify::new().provided_named::<String>("dsn")),
        ),
        (
            "an asterisk and an exclusion",
            CheckConfig::new()
                .roles("*")
                .exclude_activations("repo:prod world:real | repo:prod world:mock"),
        ),
        (
            "several spaces between the names",
            CheckConfig::new().roles("  report    plain  "),
        ),
    ] {
        let report = app.check(&config);
        assert!(report.ok(), "{what}:\n{report}");
    }

    // an exclusion of several choices forbids their combination only
    let narrow = app.check(&CheckConfig::new().exclude_activations("repo:prod world:mock"));
    assert!(!narrow.ok());
    assert_eq!(narrow.failures.len(), 1);
    assert_eq!(
        narrow.failures[0].counterexample.to_string(),
        "repo:prod, world:real"
    );
    // a set of all services is a way to the defect too
    let through_the_set = app.check(&CheckConfig::new().roles("all-roles"));
    assert_eq!(through_the_set.failures.len(), 1);
    assert_eq!(through_the_set.failures[0].issue.key, string("dsn"));
    // nothing was constructed and no role ran
    j.expect(&[]);
}

#[track_caller]
fn assert_refused(app: &App, config: CheckConfig) {
    let report = app.check(&config);
    assert!(!report.ok(), "{config:?}");
    assert_eq!(report.invalid.len(), 1, "{config:?}: {report}");
    assert!(matches!(report.into_result(), Err(Error::Definition(_))));
}

#[test]
fn the_check_refuses_what_it_cannot_understand() {
    let j = Journal::new();
    let app = checked_app(&j);
    for roles in [
        "nope report nix",
        "* -nope",
        "* report",
        "report -api",
        "-api",
        "* -",
        "report *",
        "* -api -report -plain -help -all-tasks -all-roles",
    ] {
        assert_refused(&app, CheckConfig::new().roles(roles));
    }
    for exclusions in [
        "repo:prod | mode:test",
        "repo",
        "repo:",
        "repo:staging",
        "repo:prod repo:dummy",
    ] {
        assert_refused(&app, CheckConfig::new().exclude_activations(exclusions));
    }

    // mistakes in the declaration of roles and options
    let clash = App::new(
        "test",
        module![
            task_role(&j, "a", &[]),
            make_task::<TestTask>(descriptor("a"))
                .named("other")
                .from_value(TestTask::new(&j, "other")),
        ],
    );
    let report = clash.check(&CheckConfig::new());
    assert_eq!(report.invalid.len(), 1);
    assert_eq!(
        report.invalid[0].key,
        Some(DIKey::named::<TestTask>("other"))
    );
    let mut bad = ParserDef::new();
    bad.arg("use", "", "", "");
    let with_options = App::new("test", module![task_role(&j, "a", &[])]).options(&bad);
    assert_refused(&with_options, CheckConfig::new());
    let none = App::new("test", module![make::<i32>().from_value(1)]);
    assert_refused(&none, CheckConfig::new());
    j.expect(&[]);
}

/// A binding of a role that no activation ever selects fails the check, as it fails
/// verification.
#[test]
fn the_check_finds_bindings_of_roles_that_are_never_used() {
    let j = Journal::new();
    let d = descriptor("r");
    let app = App::new(
        "test",
        module![
            make_task::<TestTask>(d.clone()).from_value(TestTask::new(&j, "default")),
            make_task::<TestTask>(d.clone())
                .tagged(Repo::Prod)
                .from_value(TestTask::new(&j, "prod")),
            make_task::<TestTask>(d)
                .tagged(Repo::Dummy)
                .from_value(TestTask::new(&j, "dummy")),
        ],
    );
    let report = app.check(&CheckConfig::new());
    assert!(!report.ok() && report.failures.is_empty(), "{report}");
    assert_eq!(report.unused.len(), 1);
    assert!(report.unused[0].tags().is_empty());
    let allowed = app.check(&CheckConfig::new().verify(Verify::new().allow_unused()));
    assert!(allowed.ok() && allowed.unused.len() == 1, "{allowed}");

    // what the launcher provides and no role uses is not such a binding
    let plain = App::new(
        "test",
        module![
            bundled(),
            task_role(&j, "t", &[]),
            service_role(&j, "s", &[])
        ],
    );
    let report = plain.check(&CheckConfig::new());
    assert!(
        report.ok() && report.unused.is_empty() && report.examined > 0,
        "{report}"
    );
}

/// A task that needs a mail server, which only one choice of an axis binds.
#[test]
fn the_example_of_a_role_that_cannot_run_without_mail() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Mail {
        Real,
        None,
    }
    impl drist::Axis for Mail {
        const NAME: &'static str = "mail";
        const CHOICES: &'static [&'static str] = &["real", "none"];
        fn index(self) -> usize {
            self as usize
        }
    }
    let j = Journal::new();
    let report_task = {
        let j = j.clone();
        move |smtp: &String| TestTask::new(&j, smtp)
    };
    let app = App::new(
        "",
        module![
            make_task::<TestTask>(Descriptor::new("report"))
                .from(report_task)
                .annotate_arg(0, "smtp"),
            make::<String>()
                .named("smtp")
                .tagged(Mail::Real)
                .from_value("smtp.internal:25".to_string()),
        ],
    );
    let report = app.check(&CheckConfig::new());
    assert!(!report.ok());
    let failures: Vec<(IssueKind, DIKey, String)> = report
        .failures
        .iter()
        .map(|f| (f.issue.kind, f.issue.key.clone(), f.under.to_string()))
        .collect();
    assert_eq!(
        failures,
        [(
            IssueKind::MissingBinding,
            string("smtp"),
            "mail:none".to_string()
        )]
    );
    // the application is not meant to run without mail
    assert!(
        app.check(&CheckConfig::new().exclude_activations("mail:none"))
            .ok()
    );
    let _ = Mail::None;
}
