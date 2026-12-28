//! With AI switched off, no `--agents` command does anything.
#![cfg(target_os = "linux")]
use std::process::Command;

#[test]
fn every_agents_command_is_refused_while_ai_is_off() {
    let home = std::env::temp_dir().join(format!("pr00fview-no-ai-{}", std::process::id()));
    std::fs::create_dir_all(home.join("pr00fview")).unwrap();
    std::fs::write(home.join("pr00fview/ai"), "agents=off\n").unwrap();
    let commands: [&[&str]; 20] = [
        &[],
        &["send", "1", "hello"],
        &["spawn", "branch", "a task"],
        &["wait"],
        &["report", "done"],
        &["status"],
        &["close"],
        &["task", "add", "x"],
        &["task", "list"],
        &["task", "list", "--all"],
        &["task", "list", "--pending"],
        &["task", "list", "--batch", "x"],
        &["task", "done", "1"],
        &["command", "set", "test", "make test"],
        &["command", "run", "test"],
        &["command", "once", "make test"],
        &["command", "stop", "1"],
        &["command", "list"],
        &["worktree", "list"],
        &["worktree", "remove", "x"],
    ];
    let outputs: Vec<_> = commands
        .into_iter()
        .map(|args| {
            Command::new(env!("CARGO_BIN_EXE_pr00fview"))
                .arg("--agents")
                .args(args)
                .current_dir(&home)
                .env_clear()
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", &home)
                .env("XDG_STATE_HOME", &home)
                .output()
                .unwrap()
        })
        .collect();
    let listed = home.join("pr00fview/task-lists").exists();
    std::fs::remove_dir_all(&home).ok();
    for out in outputs {
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains("AI is switched off"), "{said}");
    }
    assert!(!listed, "a task was stored");
}
