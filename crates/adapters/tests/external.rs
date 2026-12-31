#![cfg(unix)]

mod support;

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use pr00fview_core::{
    domain::{
        execution::{RunReport, RunRequest, Status},
        panel::{Category, Declaration, Identity, Relation},
    },
    ports::{
        execution::Execution,
        extension::{Inventory, Provider},
        files::FileReader,
    },
};
use support::{PROBED, runnable};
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
        fs::write(&program, format!("#!/bin/sh\n{PROBED}\n{script}\n")).unwrap();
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
        let found = external::installed(&self.providers).0.remove(0);
        runnable(&found.folder.join("provider.sh"));
        found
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
fn an_allowed_extension_stays_allowed_when_it_is_updated() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    fs::write(installed.folder.join("extra"), "x").unwrap();
    assert!(external::permits(&installed, Some(external::ALLOWED)).unwrap());
    setup
        .discover(&*setup.bound(&installed, Some(external::ALLOWED)))
        .unwrap();
    assert!(setup.launched());
    assert!(!external::permits(&installed, None).unwrap());
}

/// Versions up to 0.7.0 stored what the files were.
#[test]
fn a_permission_for_exact_files_is_not_widened_to_others() {
    let setup = Setup::answering(ANSWER);
    let installed = setup.installed();
    let grant = external::digest(&installed).unwrap();
    assert!(external::permits(&installed, Some(&grant)).unwrap());
    fs::write(installed.folder.join("extra"), "x").unwrap();
    assert!(!external::permits(&installed, Some(&grant)).unwrap());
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

/// Answers that every test passed, so what reaches it is seen.
struct BuiltIn;
impl Execution for BuiltIn {
    fn run(&self, request: &RunRequest, _: &AtomicBool) -> Result<RunReport, String> {
        Err(format!("built in: {}", request.file.provider))
    }
    fn fingerprint(&self, _: &RunRequest) -> Result<String, String> {
        Ok("built in".into())
    }
}

impl Setup {
    /// The manifest says that it also runs tests.
    fn running(script: &str) -> Self {
        let setup = Self::new(script);
        let manifest = MANIFEST.replace(r#""category""#, r#""runs":true,"category""#);
        fs::write(setup.source.join("pr00fview-extension.json"), manifest).unwrap();
        setup
    }

    fn results(results: &str) -> Self {
        Self::running(&format!(
            "cat > request.json\ncat <<'ANSWER'\n{{\"protocol\":1,\"results\":{results}}}\nANSWER"
        ))
    }

    fn request(&self, provider: &str, keys: &[&str]) -> RunRequest {
        let identity = |key: &str| Identity {
            provider: provider.into(),
            root: PathBuf::new(),
            path: "a.demo".into(),
            key: key.into(),
        };
        let row = |key: &&str| Declaration {
            identity: identity(key),
            label: (*key).into(),
            line: 1,
            relation: Relation::Unlinked,
            links: Vec::new(),
        };
        RunRequest {
            workspace: self.workspace.clone(),
            file: identity(""),
            rows: keys.iter().map(row).collect(),
        }
    }

    /// Runs `keys` with the permission of the files as they were installed.
    fn run(&self, keys: &[&str], cancel: bool) -> Result<RunReport, String> {
        let installed = Arc::new(vec![self.installed()]);
        fs::write(
            self.workspace.join("grant"),
            external::digest(&installed[0]).unwrap(),
        )
        .unwrap();
        external::Runs::with_grants(installed, Arc::new(BuiltIn), |workspace| {
            let grant = fs::read_to_string(workspace.join("grant")).unwrap();
            HashMap::from([("demo".to_owned(), grant)])
        })
        .run(&self.request("demo", keys), &AtomicBool::new(cancel))
    }
}

#[test]
fn an_installed_provider_gives_each_test_its_own_result() {
    let setup = Setup::results(
        r#"[{"key":"two","status":"failed","detail":"boom"},{"key":"one","status":"passed"},
        {"key":"three","status":"skipped"}]"#,
    );
    let report = setup.run(&["one", "two", "three", "four"], false).unwrap();
    let rows: Vec<_> = report
        .rows
        .iter()
        .map(|r| {
            let (status, detail) = (r.outcome.status, r.outcome.detail.as_str());
            (r.identity.key.as_str(), status, detail)
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("one", Status::Passed, ""),
            ("two", Status::Failed, "boom"),
            ("three", Status::Skipped, ""),
        ]
    );
    assert_eq!(report.summary, "Demo tests failed");
    assert_eq!(report.diagnostics, ["1 listed tests without a result"]);
    assert_eq!(report.fingerprint, None);
    let request = fs::read_to_string(setup.workspace.join("request.json")).unwrap();
    let request: serde_json::Value = serde_json::from_str(&request).unwrap();
    assert_eq!(
        request,
        serde_json::json!({"protocol":1,"method":"run","root":"","file":"a.demo",
            "tests":["one","two","three","four"]})
    );
}

#[test]
fn a_run_that_does_not_account_for_every_test_never_says_that_it_passed() {
    for (results, expected) in [
        ("[]", "Demo tests ran none of this file's tests"),
        (
            r#"[{"key":"one","status":"skipped"},{"key":"two","status":"pending"}]"#,
            "Demo tests ran none of this file's tests",
        ),
        (
            r#"[{"key":"one","status":"passed"}]"#,
            "Demo tests did not say how every test ended",
        ),
        (
            r#"[{"key":"one","status":"passed"},{"key":"two","status":"passed"}]"#,
            "Demo tests passed",
        ),
    ] {
        let report = Setup::results(results).run(&["one", "two"], false).unwrap();
        assert_eq!(report.summary, expected, "{results}");
    }
}

#[test]
fn a_failure_outside_the_listed_tests_is_not_hidden_by_them() {
    let run = |failed: &str| {
        let answer = format!(
            r#"{{"protocol":1,"failed":{failed},"results":[{{"key":"one","status":"passed"}}],"warnings":["after hook"]}}"#
        );
        Setup::running(&format!("cat > request.json; echo '{answer}'")).run(&["one"], false)
    };
    let report = run("true").unwrap();
    assert_eq!(report.summary, "Demo tests failed");
    assert_eq!(report.diagnostics, ["after hook"]);
    assert_eq!(report.rows[0].outcome.status, Status::Passed);
    assert_eq!(run("false").unwrap().summary, "Demo tests passed");
    assert!(run("\"no\"").unwrap_err().contains("failed must be"));
}

#[test]
fn one_wrong_result_rejects_all_of_them() {
    for (results, expected) in [
        (
            r#"[{"key":"one","status":"passed"},{"key":"x","status":"passed"}]"#,
            "not asked",
        ),
        (
            r#"[{"key":"one","status":"passed"},{"key":"one","status":"passed"}]"#,
            "two results",
        ),
        (
            r#"[{"key":"one","status":"passed"},{"key":"one","status":"failed"}]"#,
            "two results",
        ),
        (r#"[{"key":"one","status":"ok"}]"#, "status"),
        (r#"[{"key":"one","status":"proved"}]"#, "status"),
        (r#"[{"key":"one"}]"#, "status"),
        (r#"[{"status":"passed"}]"#, "key"),
        (r#"[{"key":"one","status":"passed","detail":3}]"#, "detail"),
        ("7", "results"),
    ] {
        let error = Setup::results(results).run(&["one"], false).unwrap_err();
        assert!(error.contains(expected), "{results}: {error}");
    }
    let answer = r#"{"protocol":1,"results":[{"key":"one","status":"passed"}]}"#;
    let run = |reply: &str| {
        Setup::running(&format!("cat > request.json; echo '{reply}'")).run(&["one"], false)
    };
    assert_eq!(run(answer).unwrap().summary, "Demo tests passed");
    let malformed = r#"{"protocol":1,"error":{},"results":[{"key":"one","status":"passed"}]}"#;
    let error = run(malformed).unwrap_err();
    assert!(error.contains("error must be a string"), "{error}");
    let failing = Setup::running(&format!("echo '{answer}'; exit 1"));
    assert!(failing.run(&["one"], false).unwrap_err().contains("failed"));
}

#[test]
fn tests_with_one_name_are_not_run_as_if_they_were_one() {
    let setup = Setup::results(r#"[{"key":"one","status":"passed"}]"#);
    let report = setup.run(&["one", "twin", "twin"], false).unwrap();
    assert_eq!(report.rows.len(), 1);
    assert_eq!(
        report.summary,
        "Demo tests did not say how every test ended"
    );
    let request = fs::read_to_string(setup.workspace.join("request.json")).unwrap();
    assert!(!request.contains("twin"), "{request}");
    let setup = Setup::results("[]");
    assert!(setup.run(&["twin", "twin"], false).is_err());
    assert!(!setup.launched());
}

#[test]
fn tests_run_only_with_permission_and_only_where_the_manifest_says_so() {
    let run = |setup: &Setup, grants: fn(&Path) -> HashMap<String, String>, provider: &str| {
        let installed = Arc::new(external::installed(&setup.providers).0);
        let runs = external::Runs::with_grants(installed, Arc::new(BuiltIn), grants);
        let request = setup.request(provider, &["one"]);
        let error = runs.run(&request, &AtomicBool::new(false)).unwrap_err();
        assert!(!setup.launched());
        (error, runs.fingerprint(&request))
    };
    let setup = Setup::results("[]");
    setup.installed();
    let (error, fingerprint) = run(&setup, |_| HashMap::new(), "demo");
    assert!(error.contains("not allowed"), "{error}");
    assert!(fingerprint.is_err());
    let old = |_: &Path| HashMap::from([("demo".to_owned(), "of other files".to_owned())]);
    assert!(run(&setup, old, "demo").0.contains("changed"));
    // The rest is still run by what ships with Pr00fview.
    let (error, fingerprint) = run(&setup, old, "vitest");
    assert_eq!(
        (error.as_str(), fingerprint),
        ("built in: vitest", Ok("built in".into()))
    );
    let lists = Setup::answering(ANSWER);
    lists.installed();
    assert_eq!(run(&lists, old, "demo").0, "built in: demo");
}

#[test]
fn a_cancelled_run_gives_no_result() {
    let setup = Setup::results(r#"[{"key":"one","status":"passed"}]"#);
    let report = setup.run(&["one"], true).unwrap();
    assert_eq!(
        (report.rows.len(), report.summary.as_str()),
        (0, "Demo tests cancelled")
    );
    assert!(!setup.launched());
}

#[test]
fn only_a_provider_of_tests_says_that_it_runs() {
    for (from, to) in [
        (
            r#""category":"tests""#,
            r#""runs":"yes","category":"tests""#,
        ),
        (
            r#""category":"tests""#,
            r#""runs":true,"category":"properties""#,
        ),
        (
            r#""category":"tests""#,
            r#""runs":true,"category":"linter""#,
        ),
    ] {
        let setup = Setup::answering(ANSWER);
        let manifest = MANIFEST.replace(from, to);
        fs::write(setup.source.join("pr00fview-extension.json"), manifest).unwrap();
        let why = external::install(&setup.source, &setup.providers).unwrap_err();
        assert!(why.to_string().contains("runs"), "{to}: {why}");
    }
}
