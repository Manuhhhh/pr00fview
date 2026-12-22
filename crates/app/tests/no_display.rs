//! Without a display server the app must say so and stop, not stay running unseen.
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn without_a_display_the_app_fails_instead_of_waiting() {
    let home = std::env::temp_dir().join(format!("pr00fview-no-display-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_pr00fview"))
        .arg(&home)
        .env_clear()
        .env("HOME", &home)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > end {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    std::fs::remove_dir_all(&home).ok();
    assert!(
        status.is_some_and(|s| !s.success()),
        "still running, or reported success"
    );
}
