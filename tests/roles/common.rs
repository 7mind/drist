//! What the tests of the role launcher share: a journal of events, roles that record what they
//! do, resources, and the launch of an application with its output and its log.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use drist::cli::{ArgDef, EntrypointArgs, ParserDef};
use drist::roles::{
    App, Buffer, Descriptor, LaunchError, LaunchFailure, RunOptions, Service, Stop, Task,
    make_service, make_task,
};
use drist::{Axis, Bound, BoxError, make};

/// Records what the roles and the resources of a test do, in order.
#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<Vec<String>>>);

impl Journal {
    pub fn new() -> Journal {
        Journal::default()
    }

    pub fn add(&self, event: impl Into<String>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event.into());
    }

    pub fn list(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    #[track_caller]
    pub fn expect(&self, want: &[&str]) {
        assert_eq!(self.list(), want, "the events");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repo {
    Prod,
    Dummy,
}

impl Axis for Repo {
    const NAME: &'static str = "repo";
    const CHOICES: &'static [&'static str] = &["prod", "dummy"];
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum World {
    Real,
    Mock,
}

impl Axis for World {
    const NAME: &'static str = "world";
    const CHOICES: &'static [&'static str] = &["real", "mock"];
    fn index(self) -> usize {
        self as usize
    }
}

/// Renders arguments compactly: free arguments, then values, then flags.
pub fn describe(args: &EntrypointArgs) -> String {
    let mut parts: Vec<String> = args.free_args.clone();
    parts.extend(
        args.values
            .iter()
            .map(|v| format!("{}={}", v.name, v.value)),
    );
    parts.extend(args.flags.iter().map(|f| format!("-{}", f.name)));
    parts.join(",")
}

/// The options of the test roles: `-p, --port` with a value and the flag `-f, -force`.
pub struct RoleOptions {
    pub def: ParserDef,
    pub port: ArgDef,
    pub force: ArgDef,
}

pub fn role_options() -> RoleOptions {
    let mut def = ParserDef::new();
    let port = def.arg("port", "p", "the port", "<n>");
    let force = def.flag("force", "f", "do it anyway");
    RoleOptions { def, port, force }
}

pub fn descriptor(id: &str) -> Descriptor {
    Descriptor::new(id)
        .doc(format!("the role {id}"))
        .options(&role_options().def)
        .free_args()
}

pub type Action = Arc<dyn Fn(&EntrypointArgs) -> Result<(), BoxError> + Send + Sync>;
pub type Step = Arc<dyn Fn() -> Result<(), BoxError> + Send + Sync>;

pub struct TestTask {
    pub id: String,
    pub journal: Journal,
    pub action: Option<Action>,
}

impl TestTask {
    pub fn new(journal: &Journal, id: &str) -> TestTask {
        TestTask {
            id: id.to_string(),
            journal: journal.clone(),
            action: None,
        }
    }

    pub fn doing(
        journal: &Journal,
        id: &str,
        action: impl Fn(&EntrypointArgs) -> Result<(), BoxError> + Send + Sync + 'static,
    ) -> TestTask {
        TestTask {
            action: Some(Arc::new(action)),
            ..TestTask::new(journal, id)
        }
    }
}

impl Task for TestTask {
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        self.journal
            .add(format!("task {}({})", self.id, describe(args)));
        match &self.action {
            Some(action) => action(args),
            None => Ok(()),
        }
    }
}

pub struct TestService {
    pub id: String,
    pub journal: Journal,
    pub on_start: Option<Step>,
    pub on_stop: Option<Step>,
}

impl TestService {
    pub fn new(journal: &Journal, id: &str) -> TestService {
        TestService {
            id: id.to_string(),
            journal: journal.clone(),
            on_start: None,
            on_stop: None,
        }
    }

    pub fn starting(
        mut self,
        step: impl Fn() -> Result<(), BoxError> + Send + Sync + 'static,
    ) -> TestService {
        self.on_start = Some(Arc::new(step));
        self
    }

    pub fn stopping(
        mut self,
        step: impl Fn() -> Result<(), BoxError> + Send + Sync + 'static,
    ) -> TestService {
        self.on_stop = Some(Arc::new(step));
        self
    }
}

impl Service for TestService {
    fn start(&self, args: &EntrypointArgs) -> Result<Stop, BoxError> {
        self.journal
            .add(format!("start {}({})", self.id, describe(args)));
        if let Some(step) = &self.on_start {
            step()?;
        }
        let (journal, id, on_stop) = (self.journal.clone(), self.id.clone(), self.on_stop.clone());
        Ok(Stop::new(move || {
            journal.add(format!("stop {id}"));
            match on_stop {
                Some(step) => step(),
                None => Ok(()),
            }
        }))
    }
}

/// A service that has nothing to stop.
pub struct NothingToStop(pub Journal);

impl Service for NothingToStop {
    fn start(&self, _: &EntrypointArgs) -> Result<Stop, BoxError> {
        self.0.add("start n");
        Ok(Stop::none())
    }
}

/// A task under the key `TestTask@id` that depends on the strings of the given names.
pub fn task_role(journal: &Journal, id: &str, deps: &[&str]) -> Bound<TestTask> {
    let (journal, name) = (journal.clone(), id.to_string());
    let mut bound = make_task::<TestTask>(descriptor(id))
        .named(id)
        .from(move || TestTask::new(&journal, &name));
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A service under the key `TestService@id` that depends on the strings of the given names.
pub fn service_role(journal: &Journal, id: &str, deps: &[&str]) -> Bound<TestService> {
    let (journal, name) = (journal.clone(), id.to_string());
    let mut bound = make_service::<TestService>(descriptor(id))
        .named(id)
        .from(move || TestService::new(&journal, &name));
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// A string named `name` that records when it is acquired and released.
pub fn resource(journal: &Journal, name: &str, deps: &[&str]) -> Bound<String> {
    let (open, close) = (journal.clone(), journal.clone());
    let (acquired, released) = (name.to_string(), name.to_string());
    let mut bound = make::<String>().named(name).from_resource(
        move || {
            open.add(format!("open {acquired}"));
            acquired.clone()
        },
        move |_: &String| close.add(format!("close {released}")),
    );
    for dep in deps {
        bound = bound.add_dependency_named::<String>(*dep);
    }
    bound
}

/// What a launch printed, logged and returned.
pub struct Outcome {
    pub out: String,
    pub log: String,
    pub result: Result<(), LaunchError>,
}

impl Outcome {
    #[track_caller]
    pub fn ok(self) -> Outcome {
        if let Err(error) = &self.result {
            panic!("the launch failed: {error}\nlog:\n{}", self.log);
        }
        self
    }

    /// The failures of a launch that must have failed.
    #[track_caller]
    pub fn failures(&self) -> &[LaunchFailure] {
        match &self.result {
            Ok(()) => panic!("the launch succeeded; log:\n{}", self.log),
            Err(error) => &error.failures,
        }
    }

    /// The only failure of a launch that must have failed with one.
    #[track_caller]
    pub fn failure(&self) -> &LaunchFailure {
        let failures = self.failures();
        assert_eq!(failures.len(), 1, "failures: {failures:?}");
        &failures[0]
    }
}

pub fn options(out: &Buffer, log: &Buffer) -> RunOptions {
    RunOptions::new().output(out.clone()).log(log.clone())
}

/// Launches the application with [`App::run`] and stops it as soon as its services have
/// started.
pub fn run(app: &App, args: &[&str]) -> Outcome {
    let (out, log) = (Buffer::new(), Buffer::new());
    let result = app.run(args, options(&out, &log).exit_immediately());
    Outcome {
        out: out.contents(),
        log: log.contents(),
        result,
    }
}

/// Launches the application with [`App::run_async`] and stops it as soon as its services have
/// started.
pub fn run_async(app: &App, args: &[&str]) -> Outcome {
    let (out, log) = (Buffer::new(), Buffer::new());
    let result = block_on(app.run_async(args, options(&out, &log).exit_immediately()));
    Outcome {
        out: out.contents(),
        log: log.contents(),
        result,
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future on this thread, parking it while the future waits.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park();
    }
}

/// A future that waits once: it wakes itself and is ready at the next poll.
pub struct YieldOnce(bool);

pub fn yield_once() -> YieldOnce {
    YieldOnce(false)
}

impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// One entry of a log in the JSON format: its fields, all strings.
pub type Entry = BTreeMap<String, String>;

/// Reads a log in the JSON format: one flat object of strings per line.
#[track_caller]
pub fn json_log(log: &str) -> Vec<Entry> {
    log.lines()
        .map(|line| parse_object(line).unwrap_or_else(|| panic!("not a JSON log line: {line:?}")))
        .collect()
}

fn parse_object(line: &str) -> Option<Entry> {
    let mut chars = line.chars().peekable();
    let mut entry = Entry::new();
    if chars.next()? != '{' {
        return None;
    }
    loop {
        let key = parse_string(&mut chars)?;
        if chars.next()? != ':' {
            return None;
        }
        let value = parse_string(&mut chars)?;
        entry.insert(key, value);
        match chars.next()? {
            ',' => continue,
            '}' => break,
            _ => return None,
        }
    }
    if chars.next().is_some() {
        return None;
    }
    Some(entry)
}

fn parse_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let code: String = (0..4).map(|_| chars.next()).collect::<Option<_>>()?;
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                }
                _ => return None,
            },
            c if u32::from(c) < 0x20 => return None,
            c => out.push(c),
        }
    }
}

/// The messages of the entries of a log in the JSON format, with their levels.
pub fn events(log: &[Entry]) -> Vec<(String, String)> {
    log.iter()
        .map(|e| (e["level"].clone(), e["msg"].clone()))
        .collect()
}
