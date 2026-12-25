//! What the task list says when its own file is the problem.
#![cfg(target_os = "linux")]
use std::{path::Path, process::Command, process::Output};

fn task(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .args(["--agents", "task"])
        .args(args)
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .output()
        .unwrap()
}

#[test]
fn a_damaged_list_is_not_blamed_on_the_terminal_service() {
    let home = std::env::temp_dir().join(format!("pr00fview-tasks-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    assert!(task(&home, &["add", "keep"]).status.success());
    let lists = home.join("pr00fview").join("task-lists");
    for entry in std::fs::read_dir(lists).unwrap() {
        let file = entry.unwrap().path();
        if file.extension().is_some_and(|kind| kind == "json") {
            std::fs::write(file, "junk").unwrap();
        }
    }
    let out = task(&home, &["done", "1"]);
    std::fs::remove_dir_all(&home).ok();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(said.contains("the task list could not be used"), "{said}");
    assert!(said.contains("damaged"), "{said}");
    assert!(!said.contains("terminal service"), "{said}");
}
