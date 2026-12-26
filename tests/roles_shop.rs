//! The example role application `roles_shop`, run as a process.
#![cfg(feature = "macros")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

/// How long a test waits for an answer of the example before it fails.
const PATIENCE: Duration = Duration::from_secs(10);

/// The directory of the profile that cargo builds into for its default profile.
const DEFAULT_PROFILE_DIR: &str = "debug";
/// The directory of the profile that `--release` selects.
const RELEASE_PROFILE_DIR: &str = "release";

/// The binary of the example, built once per test process with the cargo that runs the tests, in
/// the profile of this test.
fn shop() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(build_shop).clone()
}

fn build_shop() -> PathBuf {
    let test = std::env::current_exe().expect("the path of the test binary");
    let profile = test
        .parent()
        .and_then(|deps| deps.parent())
        .expect("the test binary is in target/<profile>/deps");
    let profile_dir = profile
        .file_name()
        .and_then(|name| name.to_str())
        .expect("the directory of the profile has a name");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut build = Command::new(cargo);
    build.current_dir(env!("CARGO_MANIFEST_DIR")).args([
        "build",
        "--quiet",
        "--example",
        "roles_shop",
    ]);
    match profile_dir {
        DEFAULT_PROFILE_DIR => {}
        RELEASE_PROFILE_DIR => {
            build.arg("--release");
        }
        other => {
            build.args(["--profile", other]);
        }
    }
    let status = build.status().expect("cargo runs");
    assert!(status.success(), "building the example failed: {status}");
    let shop = profile
        .join("examples")
        .join(format!("roles_shop{}", std::env::consts::EXE_SUFFIX));
    assert!(
        shop.exists(),
        "{} is missing after the build",
        shop.display()
    );
    shop
}

/// Kills the example when a test ends, also when it fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_api_answers_an_http_client_that_reads_the_whole_answer() {
    let mut child = Command::new(shop())
        .args([":seed", "bob:2", ":api", "--listen=127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the example starts");
    let stdout = child.stdout.take().expect("the output is piped");
    let _running = Running(child);
    let address = BufReader::new(stdout)
        .lines()
        .map(|line| line.expect("the output of the example"))
        .find_map(|line| {
            line.strip_prefix("listening on http://")
                .map(str::to_string)
        })
        .expect("the example prints its address");
    let mut stream = TcpStream::connect(&address).expect("the example accepts");
    stream.set_read_timeout(Some(PATIENCE)).expect("a timeout");
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: shop\r\nAccept: text/plain\r\n\r\n")
        .expect("the request is sent");
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .expect("the whole answer is read");
    assert!(answer.starts_with("HTTP/1.0 200 OK\r\n"), "{answer:?}");
    assert!(answer.ends_with("\r\n\r\nbob:2\n"), "{answer:?}");
}

/// The exit status of a role application after a failure.
#[cfg(target_os = "linux")]
const FAILURE: i32 = 1;

#[cfg(target_os = "linux")]
#[test]
fn a_refused_launch_exits_with_failure_when_the_standard_error_cannot_be_written() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full exists on Linux");
    let status = Command::new(shop())
        .arg(":absent")
        .stdout(Stdio::null())
        .stderr(full)
        .status()
        .expect("the example runs");
    assert_eq!(status.code(), Some(FAILURE), "{status}");
}
