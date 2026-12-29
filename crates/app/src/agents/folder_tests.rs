use super::*;

#[test]
fn a_resolved_windows_folder_is_one_cmd_can_run_in() {
    for (resolved, usable) in [
        (r"\\?\C:\work\app", r"C:\work\app"),
        (r"\\?\UNC\host\share\app", r"\\host\share\app"),
        (r"\\?\Volume{1}\app", r"\\?\Volume{1}\app"),
        ("/home/me/app", "/home/me/app"),
    ] {
        assert_eq!(plain(resolved.into()), PathBuf::from(usable), "{resolved}");
    }
}
