//! A small shop as a role application: one program with several entrypoints, of which every
//! launch runs those that its command line names.
//!
//! ```text
//! cargo run --example roles_shop -- :help
//! cargo run --example roles_shop -- :seed alice:100 bob:200 :orders   seed, then list; one repository
//! cargo run --example roles_shop -- -u repo:prod --data-dir=/tmp/shop :seed carol:7
//! cargo run --example roles_shop -- :api --listen=127.0.0.1:8080       serve until Ctrl-C
//! ```

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use drist::cli::{ArgDef, EntrypointArgs, ParserDef, RoleAppArgs};
use drist::roles::{
    App, Descriptor, Interrupt, Logger, Output, Service, Stop, Task, bundled, make_service,
    make_task,
};
use drist::{Axis, BoxError, make, module};

/// Where orders are kept: in memory, or in a file.
#[derive(Clone, Copy, Axis)]
enum Repo {
    Prod,
    Dummy,
}

#[drist::interface]
trait Orders: Send + Sync {
    fn place(&self, customer: &str, amount: u32) -> Result<String, BoxError>;
    fn list(&self) -> Result<Vec<String>, BoxError>;
}

#[derive(Default)]
struct MemoryOrders(Mutex<Vec<String>>);

impl Orders for MemoryOrders {
    fn place(&self, customer: &str, amount: u32) -> Result<String, BoxError> {
        let mut orders = self.0.lock().map_err(|_| "the orders are poisoned")?;
        orders.push(format!("{customer}:{amount}"));
        Ok(format!("order {} for {customer}: {amount}", orders.len()))
    }

    fn list(&self) -> Result<Vec<String>, BoxError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| "the orders are poisoned")?
            .clone())
    }
}

struct FileOrders(PathBuf);

impl FileOrders {
    fn open(data_dir: &DataDir) -> Result<FileOrders, BoxError> {
        std::fs::create_dir_all(&data_dir.0)?;
        Ok(FileOrders(data_dir.0.join("orders.txt")))
    }
}

impl Orders for FileOrders {
    fn place(&self, customer: &str, amount: u32) -> Result<String, BoxError> {
        let mut file = OpenOptions::new().create(true).append(true).open(&self.0)?;
        writeln!(file, "{customer}:{amount}")?;
        Ok(format!(
            "order for {customer}: {amount}, in {}",
            self.0.display()
        ))
    }

    fn list(&self) -> Result<Vec<String>, BoxError> {
        match std::fs::File::open(&self.0) {
            Ok(file) => Ok(BufReader::new(file).lines().collect::<Result<_, _>>()?),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }
}

/// The directory of the file repository, from the option `--data-dir` of the application.
struct DataDir(PathBuf);

struct AppOptions {
    def: ParserDef,
    data_dir: ArgDef,
}

fn app_options() -> AppOptions {
    let mut def = ParserDef::new();
    let data_dir = def.arg(
        "data-dir",
        "d",
        "the data directory, with -u repo:prod",
        "<dir>",
    );
    AppOptions { def, data_dir }
}

// ---- the role :seed ----

/// Places the orders that its arguments describe.
struct Seed {
    orders: Arc<dyn Orders>,
    out: Output,
}

impl Task for Seed {
    fn run(&self, args: &EntrypointArgs) -> Result<(), BoxError> {
        for arg in &args.free_args {
            let (customer, amount) = arg
                .split_once(':')
                .and_then(|(c, a)| Some((c, a.parse::<u32>().ok()?)))
                .ok_or_else(|| format!("{arg:?} is not an order: customer:amount expected"))?;
            writeln!(&self.out, "{}", self.orders.place(customer, amount)?)?;
        }
        Ok(())
    }
}

// ---- the role :orders ----

/// Lists the orders.
struct List {
    orders: Arc<dyn Orders>,
    out: Output,
}

impl Task for List {
    fn run(&self, _: &EntrypointArgs) -> Result<(), BoxError> {
        for order in self.orders.list()? {
            writeln!(&self.out, "{order}")?;
        }
        Ok(())
    }
}

// ---- the role :api ----

/// Answers every connection with the list of orders, until the application stops.
struct Api {
    orders: Arc<dyn Orders>,
    log: Logger,
    out: Output,
    listen: ArgDef,
}

/// How long the server sleeps when no connection is waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// The longest request head the server reads.
const MAX_REQUEST_HEAD: u64 = 8 * 1024;
/// How long the server waits for a request head.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Reads the head of a request, to the empty line. The server answers every request alike, but
/// it reads it first: closing a connection with unread bytes makes the system reset it, and the
/// client loses the answer.
fn read_request_head(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    let mut head = BufReader::new(stream.take(MAX_REQUEST_HEAD));
    let mut line = Vec::new();
    loop {
        line.clear();
        if head.read_until(b'\n', &mut line)? == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if line == b"\r\n" || line == b"\n" {
            return Ok(());
        }
    }
}

impl Service for Api {
    fn start(&self, args: &EntrypointArgs) -> Result<Stop, BoxError> {
        let address = args
            .find_value(&self.listen)
            .map_or("127.0.0.1:8080", |v| v.value.as_str());
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        // the address is what the role was asked for, so it goes to the output, not to the log
        writeln!(&self.out, "listening on http://{}", listener.local_addr()?)?;
        let stop = Interrupt::new();
        let (orders, log, stopping) = (Arc::clone(&self.orders), self.log.clone(), stop.clone());
        let server = std::thread::spawn(move || {
            let mut served = 0usize;
            while !stopping.is_requested() {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Err(error) = read_request_head(&stream) {
                            log.warn("the API cannot read a request", &[("error", &error)]);
                            continue;
                        }
                        served += 1;
                        let body = orders.list().map(|o| o.join("\n")).unwrap_or_default();
                        let _ = write!(
                            stream,
                            "HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\n{body}\n"
                        );
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        stopping.wait_timeout(POLL_INTERVAL);
                    }
                    Err(error) => log.error("the API cannot accept", &[("error", &error)]),
                }
            }
            served
        });
        let log = self.log.clone();
        Ok(Stop::new(move || -> Result<(), BoxError> {
            stop.request();
            let served = server.join().map_err(|_| "the server thread panicked")?;
            log.info("the API stopped", &[("requests", &served)]);
            Ok(())
        }))
    }
}

// ---- the application ----

fn shop() -> App {
    let options = app_options();
    let mut api_options = ParserDef::new();
    let listen = api_options.arg(
        "listen",
        "l",
        "the address to listen on (127.0.0.1:8080 by default)",
        "<host:port>",
    );
    let data_dir = options.data_dir.clone();
    App::new(
        "shop",
        module![
            make_task::<Seed>(
                Descriptor::new("seed")
                    .doc("place the orders given as customer:amount")
                    .free_args()
            )
            .from(|orders: Arc<dyn Orders>, out: &Output| Seed {
                orders,
                out: out.clone()
            }),
            make_task::<List>(Descriptor::new("orders").doc("list the orders")).from(
                |orders: Arc<dyn Orders>, out: &Output| List {
                    orders,
                    out: out.clone()
                }
            ),
            make_service::<Api>(
                Descriptor::new("api")
                    .doc("serve the orders over HTTP until the application is stopped")
                    .options(&api_options)
            )
            .from(
                move |orders: Arc<dyn Orders>, log: &Logger, out: &Output| Api {
                    orders,
                    log: log.clone(),
                    out: out.clone(),
                    listen: listen.clone(),
                }
            ),
            make::<dyn Orders>()
                .tagged(Repo::Dummy)
                .from(MemoryOrders::default),
            make::<dyn Orders>()
                .tagged(Repo::Prod)
                .from(FileOrders::open),
            make::<DataDir>().from(move |args: &RoleAppArgs| {
                DataDir(args.global_parameters.find_value(&data_dir).map_or_else(
                    || std::env::temp_dir().join("shop"),
                    |v| v.value.clone().into(),
                ))
            }),
            bundled(), // :help, :all-tasks, :all-roles
        ],
    )
    .version("example")
    .options(&options.def)
    .default_activation(Repo::Dummy)
}

fn main() {
    drist::roles::main(shop())
}
