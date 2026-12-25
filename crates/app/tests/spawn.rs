//! A spawn that does not open a worker leaves nothing behind in the state folder.
#![cfg(target_os = "linux")]
use std::process::Command;

#[test]
fn a_refused_spawn_removes_its_task_file() {
    let home = std::env::temp_dir().join(format!("pr00fview-spawn-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    // Outside a Pr00fview terminal every spawn is refused before anything is created.
    let out = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .args(["--agents", "spawn", "topic", "do it"])
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &home)
        .output()
        .unwrap();
    let tasks = std::fs::read_dir(home.join("pr00fview").join("tasks")).map(|found| found.count());
    std::fs::remove_dir_all(&home).ok();
    assert_eq!(out.status.code(), Some(1));
    // The folder exists: the file was written there and then removed.
    assert_eq!(tasks.unwrap(), 0);
}
