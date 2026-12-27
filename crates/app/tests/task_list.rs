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

#[test]
fn a_list_is_not_filed_under_a_folder_whose_worktrees_cannot_be_read() {
    let home = std::env::temp_dir().join(format!("pr00fview-unlisted-{}", std::process::id()));
    let broken = home.join("repo");
    std::fs::create_dir_all(&broken).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&broken)
        .status();
    assert!(init.unwrap().success());
    std::fs::write(broken.join(".git/config"), "[broken\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .args(["--agents", "task", "add", "lost"])
        .current_dir(&broken)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &home)
        .output()
        .unwrap();
    let filed = home.join("pr00fview").join("task-lists").exists();
    std::fs::remove_dir_all(&home).ok();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(!filed);
}

#[test]
fn a_task_waits_for_those_it_comes_after() {
    let home = std::env::temp_dir().join(format!("pr00fview-after-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let run = |args: &[&str]| {
        let out = task(&home, args);
        let said = [out.stdout, out.stderr].concat();
        (
            out.status.code(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    };
    run(&["add", "parser"]);
    run(&["add", "lexer"]);
    let added = run(&["add", "docs", "--after", "1", "--after", "2"]);
    let unknown = run(&["add", "lost", "--after", "9"]);
    let listed = run(&["list"]);
    let spawned = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .args(["--agents", "spawn", "topic", "write them", "--task", "3"])
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &home)
        .output()
        .unwrap();
    let first = run(&["done", "1"]);
    let second = run(&["done", "2"]);
    let again = run(&["done", "2"]);
    let after = run(&["list"]);
    std::fs::remove_dir_all(&home).ok();
    assert_eq!(added.0, Some(0), "{}", added.1);
    assert_eq!(unknown.0, Some(1), "{}", unknown.1);
    assert!(unknown.1.contains("no task 9"), "{}", unknown.1);
    assert!(
        listed.1.contains("- 3 [pending] docs (waits for 1, 2)"),
        "{}",
        listed.1
    );
    assert!(!listed.1.contains("lost"), "{}", listed.1);
    let refused = String::from_utf8_lossy(&spawned.stderr);
    assert_eq!(spawned.status.code(), Some(1), "{refused}");
    assert!(refused.contains("1 (parser), 2 (lexer)"), "{refused}");
    assert_eq!(first.1, "Task 1 is done.\n");
    assert_eq!(second.1, "Task 2 is done.\nNow ready: 3.\n");
    assert_eq!(again.1, "Task 2 is done.\n");
    assert!(!after.1.contains("waits for"), "{}", after.1);
}
