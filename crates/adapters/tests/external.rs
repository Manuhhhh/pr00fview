#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use pr00fview_core::{
    domain::panel::Category,
    ports::{
        extension::{Inventory, Provider},
        files::FileReader,
    },
};
use verify_core::{external, files::ProjectFiles};

const MANIFEST: &str = r#"{"manifest":1,"protocol":1,"id":"demo","name":"Demo tests",
"category":"tests","detect":{"file_suffixes":[".demo"]},"command":["provider.sh"]}"#;

const ANSWER: &str = r#"{"protocol":1,"declarations":[{"path":"a.demo","key":"one","label":"one","line":2,"links":["src/a.ts"]}],"warnings":["partial"]}"#;

struct Setup {
    _dir: tempfile::TempDir,
    source: PathBuf,
    providers: PathBuf,
    workspace: PathBuf,
}

impl Setup {
    fn new(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (source, providers, workspace) =
            (root.join("source"), root.join("installed"), root.join("ws"));
        fs::create_dir(&source).unwrap();
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("a.demo"), "first\nsecond\n").unwrap();
        fs::write(source.join("pr00fview-extension.json"), MANIFEST).unwrap();
        let program = source.join("provider.sh");
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            _dir: dir,
            source,
            providers,
            workspace,
        }
    }

    fn answering(answer: &str) -> Self {
        Self::new(&format!(
            "cat > request.json\ncat <<'ANSWER'\n{answer}\nANSWER"
        ))
    }

    fn installed(&self) -> external::Installed {
        external::install(&self.source, &self.providers).unwrap();
        external::installed(&self.providers).0.remove(0)
    }

    fn bound(&self, installed: &external::Installed, grant: Option<&str>) -> Box<dyn Provider> {
        external::bind(installed, &self.workspace, grant, Arc::default()).unwrap()
    }

    fn discover(&self, provider: &dyn Provider) -> Result<(usize, Vec<String>), String> {
        let files = vec![PathBuf::from("a.demo"), PathBuf::from("b.other")];
        let inventory = Inventory {
            root: &self.workspace,
            files: &files,
        };
        let detection = provider.detect(&inventory).unwrap().remove(0);
        provider
            .discover(
                &detection,
                Path::new("a.demo"),
                &ProjectFiles::new(&self.workspace) as &dyn FileReader,
            )
            .map(|d| {
                (
                    d.declarations.len(),
                    d.declarations
                        .iter()
                        .map(|d| format!("{}@{}", d.label, d.line))
                        .chain(d.warnings)
                        .collect(),
                )
            })
            .map_err(|e| e.0)
    }

    fn launched(&self) -> bool {
        self.workspace.join("request.json").exists()
    }
}

#[test]
fn installing_runs_nothing_and_detection_needs_no_process() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    assert_eq!(
        (installed.id.as_str(), installed.name.as_str()),
        ("demo", "Demo tests")
    );
    let provider = setup.bound(&installed, None);
    assert_eq!(provider.category(), Category::Tests);
    let files = vec![PathBuf::from("a.demo"), PathBuf::from("b.other")];
    let found = provider
        .detect(&Inventory {
            root: &setup.workspace,
            files: &files,
        })
        .unwrap();
    assert_eq!(found[0].files, [PathBuf::from("a.demo")]);
    assert!(!setup.launched());
}

#[test]
fn without_permission_the_process_never_starts() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    let error = setup.discover(&*setup.bound(&installed, None)).unwrap_err();
    assert!(error.contains("not allowed"), "{error}");
    assert!(!setup.launched());
}

#[test]
fn a_permitted_provider_receives_saved_text_and_lists_declarations() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    let grant = external::digest(&installed).unwrap();
    let listed = setup
        .discover(&*setup.bound(&installed, Some(&grant)))
        .unwrap();
    assert_eq!(
        listed,
        (1, vec!["one@2".to_string(), "partial".to_string()])
    );
    let request = fs::read_to_string(setup.workspace.join("request.json")).unwrap();
    assert!(request.contains(r#""protocol":1"#), "{request}");
    assert!(request.contains(r#"first\nsecond\n"#), "{request}");
}

#[test]
fn changing_the_installed_files_revokes_the_permission() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    let grant = external::digest(&installed).unwrap();
    fs::write(installed.folder.join("extra"), "x").unwrap();
    let error = setup
        .discover(&*setup.bound(&installed, Some(&grant)))
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert!(!setup.launched());
}

#[test]
fn a_broken_answer_is_an_error_and_never_a_partial_list() {
    for (answer, expected) in [
        ("not json", "invalid"),
        (r#"{"protocol":2,"declarations":[]}"#, "protocol"),
        (r#"{"protocol":1,"error":"boom"}"#, "boom"),
        (
            r#"{"protocol":1,"declarations":[{"path":"../x","key":"k","label":"l","line":1}]}"#,
            "not sent",
        ),
        (
            r#"{"protocol":1,"declarations":[{"path":"a.demo","key":"k","label":"l","line":0}]}"#,
            "line",
        ),
    ] {
        let setup = Setup::answering(answer);
        let installed = setup.installed();
        let grant = external::digest(&installed).unwrap();
        let error = setup
            .discover(&*setup.bound(&installed, Some(&grant)))
            .unwrap_err();
        assert!(error.contains(expected), "{answer}: {error}");
    }
    let setup = Setup::new("echo oops >&2; exit 3");
    let installed = setup.installed();
    let grant = external::digest(&installed).unwrap();
    let error = setup
        .discover(&*setup.bound(&installed, Some(&grant)))
        .unwrap_err();
    assert!(error.contains("oops"), "{error}");
}

#[test]
fn a_superseded_read_is_cancelled() {
    let setup = Setup::new("sleep 30");
    let installed = setup.installed();
    let grant = external::digest(&installed).unwrap();
    let cancel = Arc::new(AtomicBool::new(true));
    let provider = external::bind(&installed, &setup.workspace, Some(&grant), cancel).unwrap();
    let error = setup.discover(&*provider).unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
}

#[test]
fn incompatible_or_unsafe_packages_are_not_installed() {
    for (from, to) in [
        (r#""protocol":1"#, r#""protocol":9"#),
        (r#""manifest":1"#, r#""manifest":9"#),
        (r#""id":"demo""#, r#""id":"vitest""#),
        (r#""id":"demo""#, r#""id":"../x""#),
        (r#"["provider.sh"]"#, r#"["/bin/sh"]"#),
        (r#"["provider.sh"]"#, r#"["missing"]"#),
        (r#""category":"tests""#, r#""category":"theorems""#),
    ] {
        let setup = Setup::answering(ANSWER);
        fs::write(
            setup.source.join("pr00fview-extension.json"),
            MANIFEST.replace(from, to),
        )
        .unwrap();
        assert!(
            external::install(&setup.source, &setup.providers).is_err(),
            "{to}"
        );
        assert!(external::installed(&setup.providers).0.is_empty());
    }
    let setup = Setup::answering(ANSWER);
    symlink("/etc/hostname", setup.source.join("link")).unwrap();
    assert!(external::install(&setup.source, &setup.providers).is_err());
}

#[test]
fn permissions_are_kept_per_project_apart_from_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let (config, one, two) = (
        dir.path(),
        Path::new("/projects/one"),
        Path::new("/projects/two"),
    );
    external::set_grant_in(config, one, "demo", Some("abc")).unwrap();
    assert_eq!(external::grants_in(config, one)["demo"], "abc");
    assert!(external::grants_in(config, two).is_empty());
    external::set_grant_in(config, one, "demo", None).unwrap();
    assert!(external::grants_in(config, one).is_empty());

    // A permission is never written over what could not be read.
    let folder = config.join("pr00fview/grants");
    let file = fs::read_dir(&folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(&file, b"demo \xff\n").unwrap();
    external::set_grant_in(config, one, "other", Some("def")).unwrap();
    assert_eq!(external::grants_in(config, one)["other"], "def");
    let mut aside = file.clone().into_os_string();
    aside.push(".unread");
    assert_eq!(fs::read(aside).unwrap(), b"demo \xff\n");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(external::set_grant_in(config, one, "demo", Some("abc")).is_err());
}
