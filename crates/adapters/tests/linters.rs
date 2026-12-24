//! Installable linters through the public adapter API, on disposable folders.
#![cfg(unix)]

mod support;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use pr00fview_core::domain::diagnostic::{Diagnostic, Severity};
use support::{PROBED, runnable};
use verify_core::{external, files::ProjectFiles};

const MANIFEST: &str = r#"{"manifest":1,"protocol":1,"id":"demo-lint","name":"Demo lint",
"category":"linter","detect":{"file_suffixes":[".demo"]},"command":["lint.sh"]}"#;

struct Setup {
    _dir: tempfile::TempDir,
    installed: external::Installed,
    workspace: PathBuf,
}

impl Setup {
    fn answering(answer: &str) -> Self {
        Self::new(&format!(
            "cat > request.json\ncat <<'ANSWER'\n{answer}\nANSWER"
        ))
    }

    fn new(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (source, providers, workspace) =
            (root.join("source"), root.join("installed"), root.join("ws"));
        fs::create_dir(&source).unwrap();
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("a.demo"), "first\nsecond\n").unwrap();
        fs::write(source.join("pr00fview-extension.json"), MANIFEST).unwrap();
        let program = source.join("lint.sh");
        fs::write(&program, format!("#!/bin/sh\n{PROBED}\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        external::install(&source, &providers).unwrap();
        let installed = external::installed(&providers).0.remove(0);
        runnable(&installed.folder.join("lint.sh"));
        Self {
            _dir: dir,
            installed,
            workspace,
        }
    }

    fn lint(&self, grant: Option<&str>) -> Result<Vec<Diagnostic>, String> {
        let linter =
            external::bind_linter(&self.installed, &self.workspace, grant).expect("a linter");
        linter.lint(
            Path::new("a.demo"),
            &ProjectFiles::new(&self.workspace),
            &AtomicBool::new(false),
        )
    }

    fn allowed(&self) -> Result<Vec<Diagnostic>, String> {
        let grant = external::digest(&self.installed).unwrap();
        self.lint(Some(&grant))
    }

    fn launched(&self) -> bool {
        self.workspace.join("request.json").exists()
    }
}

#[test]
fn a_linter_is_not_a_provider_and_handles_its_suffixes() {
    let setup = Setup::answering("{}");
    assert!(external::bind(&setup.installed, &setup.workspace, None, Default::default()).is_none());
    let linter = external::bind_linter(&setup.installed, &setup.workspace, None).unwrap();
    assert_eq!(linter.name(), "Demo lint");
    assert!(linter.handles(Path::new("src/a.demo")));
    assert!(!linter.handles(Path::new("a.rs")));
    assert!(!setup.launched());
}

#[test]
fn without_permission_or_after_a_change_nothing_starts() {
    let setup = Setup::answering("{}");
    let error = setup.lint(None).unwrap_err();
    assert!(error.contains("not allowed"), "{error}");
    let error = setup.lint(Some("another digest")).unwrap_err();
    assert!(error.contains("changed since"), "{error}");
    assert!(!setup.launched());
}

#[test]
fn a_permitted_linter_gets_the_saved_text_and_reports_findings_in_line_order() {
    let setup = Setup::answering(
        r#"{"protocol":1,"diagnostics":[
            {"line":2,"severity":"warning","message":"later"},
            {"line":1,"severity":"error","message":"first"},
            {"line":2,"severity":"info","message":"hint"}]}"#,
    );
    let found: Vec<(usize, Severity, String, String)> = setup
        .allowed()
        .unwrap()
        .into_iter()
        .map(|d| (d.line, d.severity, d.message, d.source))
        .collect();
    let lint = "Demo lint".to_string();
    assert_eq!(
        found,
        [
            (1, Severity::Error, "first".into(), lint.clone()),
            (2, Severity::Warning, "later".into(), lint.clone()),
            (2, Severity::Info, "hint".into(), lint),
        ]
    );
    let request = fs::read_to_string(setup.workspace.join("request.json")).unwrap();
    for sent in [
        r#""method":"lint""#,
        r#""file":"a.demo""#,
        r#""text":"first\nsecond\n""#,
    ] {
        assert!(request.contains(sent), "{request}");
    }
}

#[test]
fn a_malformed_or_failed_answer_reports_no_findings_at_all() {
    for (answer, why) in [
        ("not json", "invalid answer"),
        (r#"{"protocol":2,"diagnostics":[]}"#, "another protocol"),
        (r#"{"protocol":1}"#, "diagnostics"),
        (r#"{"protocol":1,"error":"tool missing"}"#, "tool missing"),
        (
            r#"{"protocol":1,"diagnostics":[{"line":1,"severity":"error","message":"ok"},{"line":0,"severity":"error","message":"x"}]}"#,
            "line",
        ),
        (
            r#"{"protocol":1,"diagnostics":[{"line":1,"severity":"fatal","message":"x"}]}"#,
            "severity",
        ),
        (
            r#"{"protocol":1,"diagnostics":[{"line":1,"severity":"error"}]}"#,
            "message",
        ),
    ] {
        let error = Setup::answering(answer).allowed().unwrap_err();
        assert!(error.contains(why), "{answer}: {error}");
    }
    let error = Setup::new("echo boom >&2; exit 3").allowed().unwrap_err();
    assert!(error.contains("boom"), "{error}");
}
