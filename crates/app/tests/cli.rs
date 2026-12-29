//! `--help`, `--version`, unknown flags and arguments that are not UTF-8.
use std::ffi::OsStr;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Runs the app with a throwaway home and no display, so no window can stay open.
fn run(name: &str, args: &[&OsStr]) -> Output {
    let home = std::env::temp_dir().join(format!("pr00fview-cli-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .args(args)
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            child.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    std::fs::remove_dir_all(&home).ok();
    output
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn help_prints_the_usage_and_succeeds() {
    let output = run("help", &["--help".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    assert!(printed.starts_with("usage: pr00fview"), "{printed}");
    assert!(printed.contains("--help") && printed.contains("--version"));
}

#[test]
fn version_prints_the_version_and_succeeds() {
    let output = run("version", &["--version".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        format!("pr00fview {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn an_unknown_flag_is_a_usage_error() {
    for args in [
        &["--bogus"][..],
        &["-x"],
        &["--welcome", "-x"],
        &["a.rs", "--bogus", "module"],
        &["--help", "extra"],
    ] {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let output = run("unknown", &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(
            text(&output.stderr).contains("usage: pr00fview"),
            "{args:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn arguments_that_are_not_utf8_do_not_panic() {
    use std::os::unix::ffi::OsStrExt;
    let bad = OsStr::from_bytes(b"caf\xe9");

    // Text for an agent has to be UTF-8: a usage error.
    let output = run("text", &["--agents".as_ref(), "report".as_ref(), bad]);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));

    // A path goes on to the window, which fails here for lack of a display.
    let output = run("path", &[bad]);
    let said = text(&output.stderr);
    assert!(!output.status.success());
    assert_ne!(output.status.code(), Some(2), "{said}");
    assert!(
        !said.contains("env.rs") && !said.contains("Unicode"),
        "{said}"
    );
}
