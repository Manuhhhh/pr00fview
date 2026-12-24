//! Shared by the tests that run a program they have just written.
use std::{io::ErrorKind, path::Path, process::Command, time::Duration};

/// First line of a shell script given to [`runnable`]: it does nothing when only probed.
#[allow(
    dead_code,
    reason = "the server of the lsp tests is not a shell script"
)]
pub const PROBED: &str = r#"[ "$1" = probe ] && exit"#;

/// Another test may still hold the copy open for writing through a fork, which makes
/// running it fail with "Text file busy". Once it ran, no writer is left. The program must
/// end at once when its first argument is `probe`.
pub fn runnable(program: &Path) {
    while Command::new(program)
        .arg("probe")
        .status()
        .is_err_and(|e| e.kind() == ErrorKind::ExecutableFileBusy)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}
