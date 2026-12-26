//! `pr00fview <file>` hands the file to the window that is already running and exits.
#![cfg(unix)]

use std::process::Command;
use verify_core::{instance::Window, terminal::Env};

#[test]
fn a_running_window_takes_the_file() {
    let dir = tempfile_dir();
    let env = Env::from([("XDG_RUNTIME_DIR".into(), dir.clone().into())]);
    let (window, opened) = Window::listen(&env).unwrap();
    window.publish(None, true).unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();

    let done = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .arg("notes.txt")
        .current_dir(&dir)
        .env("XDG_RUNTIME_DIR", &dir)
        .env("HOME", &dir)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();

    let got = opened.try_recv();
    drop(window);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(done.status.success(), "{done:?}");
    assert_eq!(got, Ok(dir.join("notes.txt")));
}

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pr00fview-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}
