//! The asynchronous launch of a role application, and what the synchronous launch refuses.

#[path = "roles/common.rs"]
mod common;

use std::future::Future;
use std::pin::pin;
use std::sync::Mutex;
use std::sync::mpsc;
use std::task::{Context, Waker};

use drist::cli::EntrypointArgs;
use drist::roles::{
    App, AsyncService, AsyncStop, AsyncTask, Buffer, Descriptor, Interrupt, LaunchFailure,
    RunAllError, RunAllFailure, ShutdownInitiator, bundled, make_async_service, make_async_task,
    make_service,
};
use drist::{AsyncLifecycle, BoxError, DIKey, Error, PanicError, make, module};

use common::*;

struct AsyncTestTask {
    id: String,
    journal: Journal,
    fails: bool,
}

impl AsyncTask for AsyncTestTask {
    async fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        yield_once().await;
        self.journal
            .add(format!("async task {}({})", self.id, describe(args)));
        if self.fails {
            return Err("the async task failed".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Start,
    Stop,
    PanicOnPoll,
}

struct AsyncTestService {
    id: String,
    journal: Journal,
    fault: Fault,
}

impl AsyncService for AsyncTestService {
    async fn start(&self, args: &EntrypointArgs) -> Result<AsyncStop, BoxError> {
        yield_once().await;
        self.journal
            .add(format!("async start {}({})", self.id, describe(args)));
        match self.fault {
            Fault::Start => return Err("the async service failed to start".into()),
            Fault::PanicOnPoll => panic!("polled to death"),
            Fault::None | Fault::Stop => {}
        }
        let (journal, id, fault) = (self.journal.clone(), self.id.clone(), self.fault);
        Ok(AsyncStop::new(move || async move {
            yield_once().await;
            journal.add(format!("async stop {id}"));
            if fault == Fault::Stop {
                return Err::<(), BoxError>("the async service failed to stop".into());
            }
            Ok(())
        }))
    }
}

fn async_task(j: &Journal, id: &str) -> drist::Bound<AsyncTestTask> {
    make_async_task::<AsyncTestTask>(descriptor(id))
        .named(id)
        .from_value(AsyncTestTask {
            id: id.to_string(),
            journal: j.clone(),
            fails: false,
        })
}

fn async_service(j: &Journal, id: &str, fault: Fault) -> drist::Bound<AsyncTestService> {
    make_async_service::<AsyncTestService>(descriptor(id))
        .named(id)
        .from_value(AsyncTestService {
            id: id.to_string(),
            journal: j.clone(),
            fault,
        })
}

/// A string named `name` whose acquisition and release are awaited.
fn async_resource(j: &Journal, name: &str) -> drist::Bound<String> {
    let (journal, name) = (j.clone(), name.to_string());
    make::<String>().named(name.clone()).from(move || {
        let (journal, name) = (journal.clone(), name.clone());
        async move {
            yield_once().await;
            journal.add(format!("open {name}"));
            let closing = journal.clone();
            let closed = name.clone();
            AsyncLifecycle::new(name, move || async move {
                yield_once().await;
                closing.add(format!("close {closed}"));
            })
        }
    })
}

fn assert_send<T: Send>(_: &T) {}

#[test]
fn the_future_of_an_asynchronous_launch_is_send() {
    let app = App::new("test", module![bundled()]);
    let future = app.run_async(&[":help"], drist::roles::RunOptions::new());
    assert_send(&future);
}

#[test]
fn asynchronous_roles_start_and_stop_in_order() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            async_resource(&j, "db"),
            async_task(&j, "t1").add_dependency_named::<String>("db"),
            task_role(&j, "t2", &[]),
            async_service(&j, "s1", Fault::None),
            service_role(&j, "s2", &[]),
            async_service(&j, "s3", Fault::None),
        ],
    );
    run_async(&app, &[":s1", ":t1", "x", ":s2", ":t2", ":s3", "-f"]).ok();
    j.expect(&[
        "open db",
        "async task t1(x)",
        "task t2()",
        "async start s1()",
        "start s2()",
        "async start s3(-f)",
        "async stop s3",
        "stop s2",
        "async stop s1",
        "close db",
    ]);
}

#[test]
fn an_asynchronous_failure_at_each_step_stops_what_runs_and_releases() {
    let failing = |j: &Journal| {
        make_async_task::<AsyncTestTask>(descriptor("bad"))
            .named("bad")
            .from_value(AsyncTestTask {
                id: "bad".to_string(),
                journal: j.clone(),
                fails: true,
            })
    };
    // a task fails
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            async_resource(&j, "r"),
            async_task(&j, "t1").add_dependency_named::<String>("r"),
            failing(&j),
            async_task(&j, "t3"),
            async_service(&j, "s", Fault::None),
        ],
    );
    let outcome = run_async(&app, &[":t1", ":bad", ":t3", ":s"]);
    assert!(matches!(outcome.failure(), LaunchFailure::TaskFailed { role, .. } if role == "bad"));
    j.expect(&["open r", "async task t1()", "async task bad()", "close r"]);

    // a service fails to start, or panics when it is polled
    for fault in [Fault::Start, Fault::PanicOnPoll] {
        let j = Journal::new();
        let app = App::new(
            "test",
            module![
                async_resource(&j, "r"),
                async_service(&j, "s1", Fault::None).add_dependency_named::<String>("r"),
                service_role(&j, "s2", &[]),
                async_service(&j, "bad", fault),
                async_service(&j, "s4", Fault::None),
            ],
        );
        let outcome = run_async(&app, &[":s1", ":s2", ":bad", ":s4"]);
        match outcome.failure() {
            LaunchFailure::ServiceStartFailed { role, cause } => {
                assert_eq!(role, "bad");
                assert_eq!(
                    cause.downcast_ref::<PanicError>().map(PanicError::message),
                    (fault == Fault::PanicOnPoll).then_some("polled to death")
                );
            }
            other => panic!("{other:?}"),
        }
        j.expect(&[
            "open r",
            "async start s1()",
            "start s2()",
            "async start bad()",
            "stop s2",
            "async stop s1",
            "close r",
        ]);
    }

    // a service fails to stop: the others stop all the same
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            async_service(&j, "s1", Fault::Stop),
            async_service(&j, "s2", Fault::None),
        ],
    );
    let outcome = run_async(&app, &[":s1", ":s2"]);
    assert!(matches!(
        outcome.failure(),
        LaunchFailure::ServiceStopFailed { role, .. } if role == "s1"
    ));
    j.expect(&[
        "async start s1()",
        "async start s2()",
        "async stop s2",
        "async stop s1",
    ]);
}

/// Launches the application with `run_async` on another thread, driven by a `block_on` that
/// parks the thread while the launch waits.
fn start_async(
    app: &App,
    args: &[&str],
    interrupt: &Interrupt,
) -> std::thread::JoinHandle<Outcome> {
    let (app, interrupt) = (app.clone(), interrupt.clone());
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    std::thread::spawn(move || {
        let (out, log) = (Buffer::new(), Buffer::new());
        let result = block_on(app.run_async(&args, options(&out, &log).interrupt(interrupt)));
        Outcome {
            out: out.contents(),
            log: log.contents(),
            result,
        }
    })
}

#[test]
fn an_asynchronous_launch_waits_for_the_interrupt() {
    let j = Journal::new();
    let (up, started) = mpsc::channel::<()>();
    let up = Mutex::new(up);
    let app = App::new(
        "test",
        module![
            async_resource(&j, "db"),
            async_service(&j, "a", Fault::None).add_dependency_named::<String>("db"),
            make_service::<TestService>(descriptor("b"))
                .named("b")
                .from_value(TestService::new(&j, "b").starting(move || {
                    up.lock()
                        .unwrap()
                        .send(())
                        .map_err(|e| Box::new(e) as BoxError)
                })),
        ],
    );
    let interrupt = Interrupt::new();
    let launch = start_async(&app, &[":a", ":b"], &interrupt);
    started.recv().expect("the services start");
    j.expect(&["open db", "async start a()", "start b()"]);
    assert!(!launch.is_finished());
    interrupt.request();
    launch.join().expect("the launch ends").ok();
    j.expect(&[
        "open db",
        "async start a()",
        "start b()",
        "stop b",
        "async stop a",
        "close db",
    ]);
}

struct SelfStopping {
    shutdown: ShutdownInitiator,
    journal: Journal,
}

impl AsyncService for SelfStopping {
    async fn start(&self, _: &EntrypointArgs) -> Result<AsyncStop, BoxError> {
        self.journal.add("start");
        let shutdown = self.shutdown.clone();
        std::thread::spawn(move || shutdown.fail("done, and unhappy"));
        let journal = self.journal.clone();
        Ok(AsyncStop::new(move || async move { journal.add("stop") }))
    }
}

#[test]
fn an_asynchronous_service_ends_the_application_through_the_shutdown_initiator() {
    let j = Journal::new();
    let made = {
        let j = j.clone();
        move |shutdown: &ShutdownInitiator| SelfStopping {
            shutdown: shutdown.clone(),
            journal: j.clone(),
        }
    };
    let app = App::new(
        "test",
        module![make_async_service::<SelfStopping>(Descriptor::new("self")).from(made)],
    );
    let outcome = start_async(&app, &[":self"], &Interrupt::new())
        .join()
        .expect("the launch ends");
    assert!(matches!(outcome.failure(), LaunchFailure::Shutdown { .. }));
    j.expect(&["start", "stop"]);
}

#[test]
fn the_synchronous_launch_refuses_what_must_be_awaited_before_it_makes_anything() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            async_task(&j, "a").add_dependency_named::<String>("r"),
            task_role(&j, "sync", &["r"]),
            async_resource(&j, "slow"),
            task_role(&j, "slow-user", &["slow", "r"]),
            bundled(),
        ],
    );
    // a role declared as asynchronous
    match run(&app, &[":sync", ":a"]).failure() {
        LaunchFailure::NeedsAsync { roles, .. } => assert_eq!(roles, &["a"]),
        other => panic!("{other:?}"),
    }
    // a plan with an asynchronous constructor
    match run(&app, &[":slow-user"]).failure() {
        LaunchFailure::NeedsAsync { roles, keys } => {
            assert!(roles.is_empty());
            assert_eq!(keys, &[DIKey::named::<String>("slow")]);
        }
        other => panic!("{other:?}"),
    }
    // a bundled role that would have to run an asynchronous one
    match run(&app, &[":all-tasks"]).failure() {
        LaunchFailure::NeedsAsync { roles, .. } => assert_eq!(roles, &["a"]),
        other => panic!("{other:?}"),
    }
    j.expect(&[]);

    // the asynchronous launch runs all of them
    run_async(&app, &[":sync", ":a", ":slow-user"]).ok();
    j.expect(&[
        "open r",
        "open slow",
        "task sync()",
        "async task a()",
        "task slow-user()",
        "close slow",
        "close r",
    ]);
}

#[test]
fn the_bundled_roles_run_in_both_launches() {
    let j = Journal::new();
    let synchronous = module![
        bundled(),
        task_role(&j, "t1", &[]),
        service_role(&j, "s1", &[]),
        task_role(&j, "t2", &[]),
    ];
    let app = App::new("test", synchronous.clone());
    run(&app, &[":all-tasks", "x", ":all-roles"]).ok();
    run_async(&app, &[":all-tasks", "x", ":all-roles"]).ok();
    let once = ["task t1(x)", "task t2(x)", "start s1()", "stop s1"];
    j.expect(&[once, once].concat());

    // with asynchronous roles of both kinds among them
    j.clear();
    let mixed = App::new(
        "test",
        module![
            synchronous,
            async_task(&j, "a1"),
            async_service(&j, "as1", Fault::None),
        ],
    );
    run_async(&mixed, &[":all-tasks", ":all-roles", "y"]).ok();
    j.expect(&[
        "task t1()",
        "task t2()",
        "async task a1()",
        "start s1(y)",
        "async start as1(y)",
        "async stop as1",
        "stop s1",
    ]);
    match run(&mixed, &[":all-roles"]).failure() {
        LaunchFailure::NeedsAsync { roles, keys } => {
            assert_eq!(roles, &["as1"]);
            assert!(keys.is_empty());
        }
        other => panic!("{other:?}"),
    }

    // a failure among asynchronous roles
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            bundled(),
            async_service(&j, "a", Fault::None),
            async_service(&j, "b", Fault::Start),
        ],
    );
    match run_async(&app, &[":all-roles"]).failure() {
        LaunchFailure::ServiceStartFailed { role, cause } => {
            assert_eq!(role, "all-roles");
            let failures = &cause
                .downcast_ref::<RunAllError>()
                .expect("the error")
                .failures;
            assert!(matches!(
                &failures[..],
                [RunAllFailure::ServiceStartFailed { role, .. }] if role == "b"
            ));
        }
        other => panic!("{other:?}"),
    }
    j.expect(&["async start a()", "async start b()", "async stop a"]);
}

/// A service whose start never ends, so that a test can drop the launch while it waits.
struct Stuck(Journal);

impl AsyncService for Stuck {
    async fn start(&self, _: &EntrypointArgs) -> Result<AsyncStop, BoxError> {
        self.0.add("stuck");
        std::future::pending::<()>().await;
        unreachable!("a pending future never ends")
    }
}

#[test]
fn dropping_the_future_of_a_launch_stops_and_releases_what_it_can() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![
            resource(&j, "r", &[]),
            service_role(&j, "s1", &["r"]),
            async_service(&j, "s2", Fault::None),
            make_async_service::<Stuck>(Descriptor::new("stuck")).from_value(Stuck(j.clone())),
        ],
    );
    {
        let future = app.run_async(
            &[":s1", ":s2", ":stuck"],
            drist::roles::RunOptions::new()
                .output(std::io::sink())
                .log(std::io::sink()),
        );
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..16 {
            assert!(future.as_mut().poll(&mut context).is_pending());
        }
        j.expect(&["open r", "start s1()", "async start s2()", "stuck"]);
    }
    // the synchronous stop ran, the asynchronous one could not; then the release
    j.expect(&[
        "open r",
        "start s1()",
        "async start s2()",
        "stuck",
        "stop s1",
        "close r",
    ]);
}

#[test]
fn an_interrupt_wakes_a_future_that_waits_for_it() {
    let interrupt = Interrupt::new();
    let waiting = {
        let interrupt = interrupt.clone();
        std::thread::spawn(move || block_on(interrupt.requested()))
    };
    let requester = interrupt.clone();
    std::thread::spawn(move || requester.request());
    waiting.join().expect("the future is woken");
    assert!(interrupt.is_requested());
    // ready at once when requested before
    block_on(interrupt.requested());
}

#[test]
fn errors_of_the_library_in_an_asynchronous_launch() {
    let j = Journal::new();
    let app = App::new(
        "test",
        module![async_task(&j, "t").add_dependency::<bool>()],
    );
    assert!(matches!(
        run_async(&app, &[":t"]).failure(),
        LaunchFailure::Library(Error::Planning(_))
    ));
}

/// A service whose start, or whose asynchronous stop, never ends.
struct Pending {
    in_start: bool,
}

impl AsyncService for Pending {
    async fn start(&self, _: &EntrypointArgs) -> Result<AsyncStop, BoxError> {
        if self.in_start {
            std::future::pending::<()>().await;
        }
        Ok(AsyncStop::new(std::future::pending::<Result<(), BoxError>>))
    }
}

#[test]
fn dropping_the_future_of_a_launch_stops_the_services_that_all_roles_started() {
    // the launch is dropped while :all-roles waits, starts a service, stops one, or stops those
    // it started after a failure
    for stage in ["wait", "start", "stop", "rollback"] {
        let j = Journal::new();
        let mut module = module![
            bundled(),
            resource(&j, "db", &[]),
            service_role(&j, "s", &["db"]),
        ];
        if stage != "wait" {
            module = module![
                module,
                make_async_service::<Pending>(descriptor("p")).from_value(Pending {
                    in_start: stage == "start",
                }),
            ];
        }
        if stage == "rollback" {
            module = module![
                module,
                make_service::<TestService>(descriptor("bad"))
                    .from_value(TestService::new(&j, "bad").starting(|| Err("bad".into()))),
            ];
        }
        let mut options = drist::roles::RunOptions::new()
            .output(std::io::sink())
            .log(std::io::sink());
        if stage == "stop" {
            options = options.exit_immediately();
        }
        {
            let future = App::new("test", module).run_async(&[":all-roles"], options);
            let mut future = pin!(future);
            assert!(
                future
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending(),
                "{stage}"
            );
        }
        let mut want = vec!["open db", "start s()"];
        if stage == "rollback" {
            want.push("start bad()");
        }
        want.extend(["stop s", "close db"]);
        assert_eq!(j.list(), want, "{stage}");
    }
}
/// A waker that requests the interrupt when it is dropped.
struct RequestsWhenDropped(Interrupt);

impl std::task::Wake for RequestsWhenDropped {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.request();
    }
}

impl Drop for RequestsWhenDropped {
    fn drop(&mut self) {
        self.0.request();
    }
}

#[test]
fn a_waker_that_requests_the_interrupt_when_dropped_does_not_block_it() {
    // the waker is dropped when the future forgets it, and when another waker replaces it
    for replaced in [false, true] {
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let interrupt = Interrupt::new();
            let mut future = Box::pin(interrupt.requested());
            let waker = Waker::from(std::sync::Arc::new(RequestsWhenDropped(interrupt.clone())));
            assert!(
                future
                    .as_mut()
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            drop(waker);
            if replaced {
                let _ = future
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()));
            }
            drop(future);
            done.send(interrupt.is_requested()).expect("the test waits");
        });
        assert_eq!(
            finished.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(true),
            "replaced: {replaced}"
        );
    }
}

struct PanickingWaker;

impl std::task::Wake for PanickingWaker {
    fn wake(self: std::sync::Arc<Self>) {
        panic!("woken to death");
    }
}

#[test]
fn a_waker_that_panics_does_not_keep_the_interrupt_from_the_launch() {
    let interrupt = Interrupt::new();
    let app = App::new("test", module![service_role(&Journal::new(), "s", &[])]);
    let launch = app.run_async(
        &[":s"],
        drist::roles::RunOptions::new()
            .interrupt(interrupt.clone())
            .output(std::io::sink())
            .log(std::io::sink()),
    );
    let mut launch = pin!(launch);
    let mut other = Box::pin(interrupt.requested());
    let mut idle = Context::from_waker(Waker::noop());
    assert!(launch.as_mut().poll(&mut idle).is_pending());
    let panicking = Waker::from(std::sync::Arc::new(PanickingWaker));
    assert!(
        other
            .as_mut()
            .poll(&mut Context::from_waker(&panicking))
            .is_pending()
    );
    interrupt.request();
    assert!(launch.as_mut().poll(&mut idle).is_ready());
}
/// A future of a role that panics when it is dropped, after it completed or after it panicked.
struct Finalizer {
    panics: bool,
}

impl Future for Finalizer {
    type Output = Result<(), BoxError>;
    fn poll(self: std::pin::Pin<&mut Self>, _: &mut Context<'_>) -> std::task::Poll<Self::Output> {
        if self.panics {
            panic!("polled to death");
        }
        std::task::Poll::Ready(Ok(()))
    }
}

impl Drop for Finalizer {
    fn drop(&mut self) {
        panic!("finalized to death");
    }
}

struct FinalizedTask {
    panics: bool,
}

impl AsyncTask for FinalizedTask {
    fn run(&self, _: &EntrypointArgs) -> impl Future<Output = Result<(), BoxError>> + Send {
        Finalizer {
            panics: self.panics,
        }
    }
}

#[test]
fn a_future_of_a_role_that_panics_when_dropped_is_the_failure_of_the_role() {
    for panics in [false, true] {
        let app = App::new(
            "test",
            module![
                make_async_task::<FinalizedTask>(descriptor("f"))
                    .from_value(FinalizedTask { panics })
            ],
        );
        match run_async(&app, &[":f"]).failure() {
            LaunchFailure::TaskFailed { role, cause } => {
                assert_eq!(role, "f");
                assert!(cause.downcast_ref::<PanicError>().is_some(), "{cause}");
            }
            other => panic!("{other:?}"),
        }
    }
}

/// A component that can be declared as a task or a service, synchronous or asynchronous.
struct Versatile {
    id: &'static str,
    journal: Journal,
}

impl Versatile {
    fn made(j: &Journal, id: &'static str) -> Versatile {
        j.add(format!("made {id}"));
        Versatile {
            id,
            journal: j.clone(),
        }
    }
}

impl drist::roles::Task for Versatile {
    fn run(&self, _: &EntrypointArgs) -> Result<(), BoxError> {
        self.journal.add(format!("task {}", self.id));
        Ok(())
    }
}

impl AsyncTask for Versatile {
    async fn run(&self, _: &EntrypointArgs) -> Result<(), BoxError> {
        self.journal.add(format!("async task {}", self.id));
        Ok(())
    }
}

impl drist::roles::Service for Versatile {
    fn start(&self, _: &EntrypointArgs) -> Result<drist::roles::Stop, BoxError> {
        self.journal.add(format!("start {}", self.id));
        Ok(drist::roles::Stop::none())
    }
}

#[test]
fn declarations_of_one_role_that_disagree_are_refused_before_anything_is_made() {
    use drist::roles::{CheckConfig, DeclarationError, RoleDifference, make_task};
    let j = Journal::new();
    let dummy = {
        let j = j.clone();
        move || Versatile::made(&j, "dummy")
    };
    let prod = {
        let j = j.clone();
        move || Versatile::made(&j, "prod")
    };
    let cases = [
        // asynchronous only under one condition, either way round
        (
            module![
                make_task::<Versatile>(descriptor("v"))
                    .tagged(Repo::Dummy)
                    .from(dummy.clone()),
                make_async_task::<Versatile>(descriptor("v"))
                    .tagged(Repo::Prod)
                    .from(prod.clone()),
            ],
            RoleDifference::Async,
        ),
        (
            module![
                make_async_task::<Versatile>(descriptor("v")).from(dummy.clone()),
                make_task::<Versatile>(descriptor("v"))
                    .tagged(Repo::Prod)
                    .from(prod.clone()),
            ],
            RoleDifference::Async,
        ),
        (
            module![
                make_task::<Versatile>(descriptor("v"))
                    .tagged(Repo::Dummy)
                    .from(dummy.clone()),
                make_service::<Versatile>(descriptor("v"))
                    .tagged(Repo::Prod)
                    .from(prod.clone()),
            ],
            RoleDifference::Kind,
        ),
        (
            module![
                make_task::<Versatile>(descriptor("v"))
                    .tagged(Repo::Dummy)
                    .from(dummy.clone()),
                make_task::<Versatile>(Descriptor::new("v"))
                    .tagged(Repo::Prod)
                    .from(prod.clone()),
            ],
            RoleDifference::Descriptor,
        ),
    ];
    for (module, difference) in cases {
        let app = App::new("test", module![bundled(), module]);
        for args in [["-u", "repo:prod", ":v"], ["-u", "repo:prod", ":all-tasks"]] {
            for outcome in [run(&app, &args), run_async(&app, &args)] {
                match outcome.failure() {
                    LaunchFailure::Declaration(DeclarationError::RoleDeclarationsDisagree {
                        role,
                        key,
                        first,
                        second,
                        differences,
                    }) => {
                        assert_eq!(role, "v");
                        assert_eq!(*key, DIKey::of::<Versatile>());
                        assert!(first.file().ends_with("roles_async.rs"), "{first}");
                        assert!(first.line() < second.line(), "{first} {second}");
                        assert_eq!(differences, &[difference]);
                    }
                    other => panic!("{difference:?} {args:?}: {other:?}"),
                }
            }
        }
        let report = app.check(&CheckConfig::new());
        assert!(!report.ok());
        assert!(
            report
                .invalid
                .iter()
                .any(|e| e.key == Some(DIKey::of::<Versatile>())),
            "{report}"
        );
    }
    j.expect(&[]);

    // declarations that agree: the activation selects the binding that runs
    let app = App::new(
        "test",
        module![
            make_async_task::<Versatile>(descriptor("v"))
                .tagged(Repo::Dummy)
                .from(dummy),
            make_async_task::<Versatile>(descriptor("v"))
                .tagged(Repo::Prod)
                .from(prod),
        ],
    );
    run_async(&app, &["-u", "repo:prod", ":v"]).ok();
    j.expect(&["made prod", "async task prod"]);
}

/// A waker that reports that it was woken.
struct Reports(Mutex<mpsc::Sender<()>>);

impl std::task::Wake for Reports {
    fn wake(self: std::sync::Arc<Self>) {
        let _ = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send(());
    }
}

/// What a waker panics with, whose destructor panics as well.
struct PanickingPayload;

impl Drop for PanickingPayload {
    fn drop(&mut self) {
        panic!("dropped to death");
    }
}

struct PayloadPanickingWaker;

impl std::task::Wake for PayloadPanickingWaker {
    fn wake(self: std::sync::Arc<Self>) {
        std::panic::panic_any(PanickingPayload);
    }
}

#[test]
fn a_waker_that_panics_does_not_keep_the_other_wakers_from_being_woken() {
    let panicking = [
        Waker::from(std::sync::Arc::new(PanickingWaker)),
        Waker::from(std::sync::Arc::new(PayloadPanickingWaker)),
    ];
    for panicking in panicking {
        let interrupt = Interrupt::new();
        let mut first = Box::pin(interrupt.requested());
        let mut second = Box::pin(interrupt.requested());
        assert!(
            first
                .as_mut()
                .poll(&mut Context::from_waker(&panicking))
                .is_pending()
        );
        let (woken, wakes) = mpsc::channel();
        let reporting = Waker::from(std::sync::Arc::new(Reports(Mutex::new(woken))));
        assert!(
            second
                .as_mut()
                .poll(&mut Context::from_waker(&reporting))
                .is_pending()
        );
        let requester = interrupt.clone();
        std::thread::spawn(move || requester.request())
            .join()
            .expect("the request returns although a waker panics");
        assert_eq!(
            wakes.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(())
        );
        assert!(
            second
                .as_mut()
                .poll(&mut Context::from_waker(&reporting))
                .is_ready()
        );
    }
}

#[test]
fn whether_the_plan_of_a_role_must_be_awaited_can_depend_on_the_activation() {
    // the role is synchronous under both choices; its constructor is asynchronous under one
    let j = Journal::new();
    let (dummy, prod) = (j.clone(), j.clone());
    let app = App::new(
        "test",
        module![
            drist::roles::make_task::<TestTask>(descriptor("t"))
                .tagged(Repo::Dummy)
                .from(move || TestTask::new(&dummy, "dummy")),
            drist::roles::make_task::<TestTask>(descriptor("t"))
                .tagged(Repo::Prod)
                .from(move || {
                    let prod = prod.clone();
                    async move { TestTask::new(&prod, "prod") }
                }),
        ],
    );
    run(&app, &["-u", "repo:dummy", ":t"]).ok();
    match run(&app, &["-u", "repo:prod", ":t"]).failure() {
        LaunchFailure::NeedsAsync { roles, keys } => {
            assert!(roles.is_empty(), "{roles:?}");
            assert_eq!(keys, &[DIKey::of::<TestTask>()]);
        }
        other => panic!("{other:?}"),
    }
    run_async(&app, &["-u", "repo:prod", ":t"]).ok();
    j.expect(&["task dummy()", "task prod()"]);
}
