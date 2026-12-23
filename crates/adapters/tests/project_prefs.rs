use pr00fview_core::domain::panel::Mode;
use std::{fs, path::PathBuf};
use verify_core::project_prefs::{ProviderPrefs, load_in, save_in, set_mode_in};

fn setup() -> (tempfile::TempDir, tempfile::TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

fn prefs_file(config: &std::path::Path) -> PathBuf {
    let dir = config.join("pr00fview/projects");
    fs::read_dir(dir).unwrap().next().unwrap().unwrap().path()
}

#[test]
fn defaults_to_auto_without_a_file() {
    let (config, root) = setup();
    let prefs = load_in(config.path(), root.path());
    assert!(prefs.problems.is_empty());
    assert_eq!(prefs.get("vitest"), ProviderPrefs::default());
    assert_eq!(prefs.get("vitest").mode, Mode::Auto);
}

#[test]
fn roundtrips_mode_and_manual_files() {
    let (config, root) = setup();
    let p = ProviderPrefs {
        mode: Mode::On,
        manual_files: vec![PathBuf::from("src/my file.ts"), PathBuf::from("a/b.ts")],
    };
    save_in(config.path(), root.path(), "tla", &p).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert!(loaded.problems.is_empty());
    assert_eq!(loaded.get("tla"), p);
    assert!(!root.path().join(".pr00fview").exists());
}

#[test]
fn set_mode_keeps_other_providers() {
    let (config, root) = setup();
    let p = ProviderPrefs {
        mode: Mode::On,
        manual_files: vec![PathBuf::from("m.ts")],
    };
    save_in(config.path(), root.path(), "tla", &p).unwrap();
    set_mode_in(config.path(), root.path(), "vitest", Mode::Off).unwrap();
    set_mode_in(config.path(), root.path(), "tla", Mode::Auto).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("vitest").mode, Mode::Off);
    assert_eq!(loaded.get("tla").mode, Mode::Auto);
    assert_eq!(loaded.get("tla").manual_files, vec![PathBuf::from("m.ts")]);
}

#[test]
fn garbage_gives_defaults_and_a_problem() {
    let (config, root) = setup();
    save_in(
        config.path(),
        root.path(),
        "vitest",
        &ProviderPrefs::default(),
    )
    .unwrap();
    let file = prefs_file(config.path());
    fs::write(&file, b"\xff\x00garbage\nnot a file").unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("vitest"), ProviderPrefs::default());
    assert!(!loaded.problems.is_empty());
}

#[test]
fn wrong_version_gives_defaults_and_a_problem() {
    let (config, root) = setup();
    save_in(
        config.path(),
        root.path(),
        "vitest",
        &ProviderPrefs {
            mode: Mode::Off,
            manual_files: vec![],
        },
    )
    .unwrap();
    let file = prefs_file(config.path());
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("prefs 1", "prefs 2");
    fs::write(&file, text).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("vitest").mode, Mode::Auto);
    assert!(!loaded.problems.is_empty());
}

#[test]
fn unknown_mode_and_keys_only_affect_their_entry() {
    let (config, root) = setup();
    save_in(
        config.path(),
        root.path(),
        "tla",
        &ProviderPrefs {
            mode: Mode::Off,
            manual_files: vec![],
        },
    )
    .unwrap();
    let file = prefs_file(config.path());
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("vitest sometimes\nvitest bogus x\n");
    fs::write(&file, text).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("tla").mode, Mode::Off);
    assert_eq!(loaded.get("vitest").mode, Mode::Auto);
    assert_eq!(loaded.problems.len(), 2);
}

#[test]
fn root_mismatch_is_ignored() {
    let (config, root) = setup();
    save_in(
        config.path(),
        root.path(),
        "vitest",
        &ProviderPrefs {
            mode: Mode::Off,
            manual_files: vec![],
        },
    )
    .unwrap();
    let file = prefs_file(config.path());
    let text = fs::read_to_string(&file).unwrap();
    let forged = text
        .lines()
        .map(|l| {
            if l.starts_with("root ") {
                "root /somewhere/else"
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&file, forged).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("vitest").mode, Mode::Auto);
    assert!(!loaded.problems.is_empty());
}

#[test]
fn unsafe_manual_paths_are_rejected() {
    let (config, root) = setup();
    for bad in ["/etc/passwd", "../x.ts", "a/../../x.ts", ""] {
        let p = ProviderPrefs {
            mode: Mode::On,
            manual_files: vec![PathBuf::from(bad)],
        };
        assert!(
            save_in(config.path(), root.path(), "tla", &p).is_err(),
            "{bad}"
        );
    }
    assert!(
        !config.path().join("pr00fview/projects").exists()
            || fs::read_dir(config.path().join("pr00fview/projects"))
                .unwrap()
                .next()
                .is_none()
    );

    save_in(
        config.path(),
        root.path(),
        "tla",
        &ProviderPrefs {
            mode: Mode::On,
            manual_files: vec![PathBuf::from("ok.ts")],
        },
    )
    .unwrap();
    let file = prefs_file(config.path());
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("tla file /etc/passwd\ntla file ../x.ts\n");
    fs::write(&file, text).unwrap();
    let loaded = load_in(config.path(), root.path());
    assert_eq!(loaded.get("tla").manual_files, vec![PathBuf::from("ok.ts")]);
    assert_eq!(loaded.problems.len(), 2);
}

#[cfg(unix)]
#[test]
fn failed_write_keeps_previous_file() {
    use std::os::unix::fs::PermissionsExt;
    let (config, root) = setup();
    set_mode_in(config.path(), root.path(), "vitest", Mode::Off).unwrap();
    let file = prefs_file(config.path());
    let before = fs::read(&file).unwrap();
    let dir = file.parent().unwrap().to_path_buf();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let denied = fs::File::create(dir.join("probe")).is_err();
    let result = set_mode_in(config.path(), root.path(), "vitest", Mode::On);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if !denied {
        return; // running with privileges that ignore permissions
    }
    assert!(result.is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(
        load_in(config.path(), root.path()).get("vitest").mode,
        Mode::Off
    );
}

#[test]
fn two_roots_do_not_share_a_file() {
    let config = tempfile::tempdir().unwrap();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    set_mode_in(config.path(), a.path(), "vitest", Mode::Off).unwrap();
    assert_eq!(
        load_in(config.path(), b.path()).get("vitest").mode,
        Mode::Auto
    );
    set_mode_in(config.path(), b.path(), "vitest", Mode::On).unwrap();
    assert_eq!(
        load_in(config.path(), a.path()).get("vitest").mode,
        Mode::Off
    );
    assert_eq!(
        fs::read_dir(config.path().join("pr00fview/projects"))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn saving_never_loses_what_could_not_be_understood_or_read() {
    let (config, root) = setup();
    let off = ProviderPrefs {
        mode: Mode::Off,
        manual_files: vec![],
    };
    save_in(config.path(), root.path(), "tla", &off).unwrap();
    let file = prefs_file(config.path());
    let newer = fs::read_to_string(&file)
        .unwrap()
        .replace("prefs 1", "prefs 2");
    fs::write(&file, &newer).unwrap();
    save_in(config.path(), root.path(), "vitest", &off).unwrap();
    let mut aside = file.clone().into_os_string();
    aside.push(".unread");
    assert_eq!(fs::read_to_string(&aside).unwrap(), newer);
    assert_eq!(
        load_in(config.path(), root.path()).get("vitest").mode,
        Mode::Off
    );

    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(save_in(config.path(), root.path(), "vitest", &off).is_err());
    assert!(file.is_dir());
}
