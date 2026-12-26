//! The example role application `roles_shop`, run as a process.
#![cfg(feature = "macros")]

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The binary of the example, which `cargo test` builds next to the directory of this test.
fn shop() -> PathBuf {
    let test = std::env::current_exe().expect("the path of the test binary");
    let profile = test
        .parent()
        .and_then(|deps| deps.parent())
        .expect("the test binary is in target/<profile>/deps");
    let shop = profile
        .join("examples")
        .join(format!("roles_shop{}", std::env::consts::EXE_SUFFIX));
    assert!(
        shop.exists(),
        "{} is missing: the examples are built by `cargo test` without a target filter",
        shop.display()
    );
    shop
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
