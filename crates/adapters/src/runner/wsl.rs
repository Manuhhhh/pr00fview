//! What Pr00fview and `wsl.sh` tell each other. The script does its work inside Linux; here
//! its answer is read, and one that is not whole is never the result of a check.
use std::{
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use pr00fview_core::domain::verdict::Diagnostics;

use crate::{supervisor::OUTPUT_LIMIT, verify::CHECK_SCRIPT};

const SCRIPT: &str = include_str!("wsl.sh");

/// How long the script gets to kill the check and to clean after it is told to stop.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// The longest whole answer: its first line and both outputs.
const ANSWER_LIMIT: usize = 2 * OUTPUT_LIMIT + 128;

/// Where a folder of Windows is for WSL.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The one that holds it; `None` for a drive of Windows, which the default one can read.
    pub distribution: Option<String>,
    /// With `/`: from the root of that distribution, or with the letter of its drive.
    pub path: String,
}

/// `None` for a folder WSL may not reach, such as one of another computer.
pub(super) fn place(folder: &Path) -> Option<Place> {
    let path = folder.to_str()?.replace('\\', "/");
    let path = match path.strip_prefix("//?/UNC/") {
        Some(shared) => format!("//{shared}"),
        None => path.strip_prefix("//?/").unwrap_or(&path).to_owned(),
    };
    if let Some(shared) = path.strip_prefix("//") {
        let (server, rest) = shared.split_once('/')?;
        if !["wsl$", "wsl.localhost"]
            .iter()
            .any(|name| server.eq_ignore_ascii_case(name))
        {
            return None;
        }
        let (distribution, path) = rest.split_once('/').unwrap_or((rest, ""));
        return (!distribution.is_empty()).then(|| Place {
            distribution: Some(distribution.to_owned()),
            path: format!("/{path}"),
        });
    }
    let drive = path.as_bytes();
    (drive.len() > 2 && drive[0].is_ascii_alphabetic() && &drive[1..3] == b":/").then_some(Place {
        distribution: None,
        path,
    })
}

/// Runs the check with `shell`, a command that starts a POSIX shell inside Linux, on `files`
/// beside the `toolchain`.
pub(super) fn run(
    mut shell: Command,
    toolchain: &str,
    files: &[(String, Vec<u8>)],
    timeout: Option<Duration>,
) -> Result<Diagnostics, String> {
    let request = request(toolchain, files)?;
    // The script comes first in its input: no argument has to survive the quoting of Windows.
    let load = format!("eval \"$(head -c {})\"", SCRIPT.len());
    let mut child = shell
        .args(["-c", &load])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start WSL: {e}"))?;
    let (mut stdin, stdout, stderr) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (stop, stopped) = mpsc::channel::<()>();
    thread::spawn(move || {
        if let Some(stdin) = &mut stdin {
            let _ = stdin.write_all(&request).and_then(|()| stdin.flush());
        }
        // Closing the input tells the script to stop, so it is held until then.
        let _ = stopped.recv();
    });
    let (answer, answered) = mpsc::channel();
    let errors = thread::spawn(move || read(stderr, OUTPUT_LIMIT));
    thread::spawn(move || {
        let output = read(stdout, ANSWER_LIMIT);
        let _ = answer.send((output, errors.join().unwrap_or_default()));
    });
    let told = match timeout {
        Some(limit) => answered.recv_timeout(limit),
        None => answered.recv().map_err(RecvTimeoutError::from),
    };
    drop(stop);
    let Ok((output, errors)) = told else {
        let _ = answered.recv_timeout(STOP_GRACE);
        let _ = child.kill();
        let _ = child.wait();
        let secs = timeout.map_or(0.0, |t| t.as_secs_f64());
        return Err(format!(
            "{CHECK_SCRIPT} timed out after {secs}s and was killed"
        ));
    };
    let status = child
        .wait()
        .map_err(|e| format!("waiting for WSL failed: {e}"))?;
    match parse(&output).filter(|_| status.success()) {
        Some(result) => result,
        None => {
            let said = format!("{}\n{}", text(&errors), text(&output));
            Err(format!("WSL did not run the check: {}", said.trim()))
        }
    }
}

/// Keeps at most `limit` bytes. The rest is read too, so the script can end.
fn read(pipe: Option<impl Read>, limit: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.by_ref().take(limit as u64).read_to_end(&mut bytes);
        let _ = io::copy(&mut pipe, &mut io::sink());
    }
    bytes
}

fn request(toolchain: &str, files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    if toolchain.contains('\n') {
        return Err("the path of the project has a line break".into());
    }
    let mut request = format!("{SCRIPT}{toolchain}\n").into_bytes();
    for (path, bytes) in files {
        if path.ends_with(".sh") && bytes.windows(2).any(|pair| pair == b"\r\n") {
            return Err(format!(
                "{path} has Windows line endings (CRLF), which Linux cannot run: save it with LF"
            ));
        }
        request.extend_from_slice(format!("{path}\n{}\n", bytes.len()).as_bytes());
        request.extend_from_slice(bytes);
    }
    request.push(b'\n');
    Ok(request)
}

/// The answer of the script; `None` when it is not one, or not all of it.
fn parse(output: &[u8]) -> Option<Result<Diagnostics, String>> {
    let end = output.iter().position(|&byte| byte == b'\n')?;
    let head = std::str::from_utf8(&output[..end]).ok()?;
    let ["pr00fview-check", how, code, stdout, stderr] = head.split(' ').collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let (stdout, stderr) = (stdout.parse::<usize>().ok()?, stderr.parse::<usize>().ok()?);
    // The sizes tell that it was cut, however much of it was kept.
    if stdout.max(stderr) > OUTPUT_LIMIT {
        return Some(Err(format!(
            "{CHECK_SCRIPT} printed more output than the {OUTPUT_LIMIT} bytes that are kept"
        )));
    }
    let written = &output[end + 1..];
    if written.len() != stdout.checked_add(stderr)? {
        return None;
    }
    let exit_code = Some(code.parse().ok()?);
    match how {
        "done" => Some(Ok(Diagnostics {
            exit_code,
            stdout: String::from_utf8_lossy(&written[..stdout]).into_owned(),
            stderr: String::from_utf8_lossy(&written[stdout..]).into_owned(),
            error: None,
        })),
        "held" => Some(Err(format!(
            "{CHECK_SCRIPT} ended but left a program holding its output, which is incomplete"
        ))),
        _ => None,
    }
}

/// `wsl.exe` writes its own messages in UTF-16 when it is not installed yet.
fn text(bytes: &[u8]) -> String {
    if bytes.contains(&0) {
        let (units, _) = bytes.as_chunks::<2>();
        let units: Vec<_> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{fs, time::Instant};

    use super::*;
    use crate::verify::LEAN_SPEC;

    /// Runs `check` with the shell of this system, which is what WSL would start.
    fn check(body: &str, timeout: Option<Duration>) -> Result<Diagnostics, String> {
        check_with(shell(), body, timeout)
    }

    fn check_with(
        shell: Command,
        body: &str,
        timeout: Option<Duration>,
    ) -> Result<Diagnostics, String> {
        let toolchain = tempfile::tempdir().unwrap();
        fs::write(toolchain.path().join("lean"), "trusted").unwrap();
        let files = [
            (
                CHECK_SCRIPT.to_owned(),
                format!("#!/bin/sh\n{body}\n").into_bytes(),
            ),
            (
                LEAN_SPEC.to_owned(),
                b"no line break \xff\0 at the end".to_vec(),
            ),
        ];
        run(shell, toolchain.path().to_str().unwrap(), &files, timeout)
    }

    fn shell() -> Command {
        Command::new("/bin/sh")
    }

    #[test]
    fn folders_of_windows_are_found_from_linux() {
        let at = |path: &str| {
            place(Path::new(path)).map(|place| (place.distribution.unwrap_or_default(), place.path))
        };
        let found = |distribution: &str, path: &str| Some((distribution.into(), path.into()));
        assert_eq!(at(r"C:\code\a b"), found("", "C:/code/a b"));
        assert_eq!(at(r"\\?\C:\code"), found("", "C:/code"));
        for root in [
            r"\\wsl$\Debian",
            r"\\WSL.localhost\Debian",
            r"\\?\UNC\wsl.localhost\Debian",
        ] {
            assert_eq!(at(&format!(r"{root}\home\ñ")), found("Debian", "/home/ñ"));
            assert_eq!(at(root), found("Debian", "/"));
        }
        for refused in [
            r"\\server\share\a",
            r"\\wsl$\",
            "relative",
            r"C:relative",
            "/unix",
        ] {
            assert_eq!(at(refused), None, "{refused}");
        }
    }

    #[test]
    fn the_check_runs_on_the_files_and_its_two_outputs_come_back_apart() {
        let done = check(
            "test -x verification/check.sh && cat .aeneas/lean && cat verification/*.lean\n\
             echo 'pr00fview-check done 0 0 0'; echo wrong >&2; exit 7",
            None,
        )
        .unwrap();
        assert_eq!(done.exit_code, Some(7));
        let spec = "trustedno line break \u{fffd}\0 at the end";
        assert_eq!(done.stdout, format!("{spec}pr00fview-check done 0 0 0\n"));
        assert_eq!(done.stderr, "wrong\n");
        // More than what a pipe holds, in both.
        let long = check(
            "head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2",
            None,
        )
        .unwrap();
        assert_eq!((long.stdout.len(), long.stderr.len()), (300_000, 300_000));
        assert_eq!(check("kill -9 $$", None).unwrap().exit_code, Some(137));
    }

    #[test]
    fn the_limit_kills_what_the_check_started_and_removes_its_folder() {
        let told = tempfile::NamedTempFile::new().unwrap();
        let body = format!(
            "sleep 60 &\necho $! $PWD >'{}'\nwait",
            told.path().display()
        );
        let started = Instant::now();
        let error = check(&body, Some(Duration::from_millis(500))).unwrap_err();
        assert!(error.contains("timed out after 0.5s"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(20));
        let told = fs::read_to_string(told.path()).unwrap();
        let (pid, folder) = told.trim().split_once(' ').unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let left = || {
            let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            (!state.is_empty() && !state.contains(") Z")) || Path::new(folder).exists()
        };
        while left() {
            assert!(Instant::now() < until, "{pid} or {folder} is left");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_limit_removes_the_folder_with_a_program_out_of_reach_holding_the_output() {
        let told = tempfile::NamedTempFile::new().unwrap();
        let body = format!(
            "setsid sleep 12 &\necho $PWD >'{}'\nsleep 60",
            told.path().display()
        );
        let started = Instant::now();
        let error = check(&body, Some(Duration::from_millis(500))).unwrap_err();
        assert!(error.contains("timed out after 0.5s"), "{error}");
        assert!(started.elapsed() < STOP_GRACE, "it was not stopped at once");
        let stage = fs::read_to_string(told.path()).unwrap();
        let work = Path::new(stage.trim()).parent().unwrap();
        assert!(work.to_str().unwrap().contains("pr00fview-verify-"));
        assert!(!work.exists(), "{} is left", work.display());
    }

    #[test]
    fn the_limit_kills_a_check_that_removed_the_folder_it_runs_in() {
        let told = tempfile::NamedTempFile::new().unwrap();
        let body = format!(
            "echo $$ >'{}'\nrm -rf \"$(dirname \"$PWD\")\"\nsleep 60",
            told.path().display()
        );
        check(&body, Some(Duration::from_millis(500))).unwrap_err();
        let pid = fs::read_to_string(told.path()).unwrap();
        let state = fs::read_to_string(format!("/proc/{}/stat", pid.trim())).unwrap_or_default();
        assert!(
            state.is_empty() || state.contains(") Z"),
            "it goes on: {state}"
        );
    }

    #[test]
    fn an_output_that_could_not_be_saved_whole_is_never_a_result() {
        // A limit on the size of files cuts it as a full disk would.
        let mut shell = shell();
        shell.args(["-c", "ulimit -f 1; exec /bin/sh \"$@\"", "sh"]);
        let result = check_with(shell, "printf '%05000d' 0", None);
        assert!(result.is_err(), "a cut output passed for a whole one");
    }

    #[test]
    fn a_program_left_writing_is_told_as_such_and_not_as_a_failure_of_wsl() {
        let writes = "while :; do echo more; done";
        let body = format!("setsid timeout 12 sh -c '{writes}' &\necho evidence");
        let error = check(&body, None).unwrap_err();
        assert!(
            error.contains("holding its output"),
            "{}",
            &error[..error.len().min(200)]
        );
    }

    #[test]
    fn a_program_left_holding_the_output_is_an_error_and_a_quiet_one_is_not() {
        let started = Instant::now();
        let error = check("setsid sleep 20 &\necho evidence", None).unwrap_err();
        assert!(error.contains("holding its output"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(15));
        let done = check("setsid sleep 15 >/dev/null 2>&1 &\necho evidence", None).unwrap();
        assert_eq!((done.exit_code, &*done.stdout), (Some(0), "evidence\n"));
    }

    #[test]
    fn output_over_the_limit_is_never_the_result_of_a_check() {
        for to in ["", ">&2"] {
            let body = format!("head -c {} /dev/zero {to}", OUTPUT_LIMIT + 1);
            let error = check(&body, None).unwrap_err();
            assert!(error.contains("more output than"), "{error:.200}");
        }
        let whole = check(&format!("head -c {OUTPUT_LIMIT} /dev/zero"), None).unwrap();
        assert_eq!(whole.stdout.len(), OUTPUT_LIMIT);
    }

    #[test]
    fn what_is_not_a_whole_answer_is_never_the_result_of_a_check() {
        let missing = run(shell(), "/nowhere/.aeneas", &[], None).unwrap_err();
        assert!(missing.contains("trusted .aeneas unavailable"), "{missing}");
        let absent = "The Windows Subsystem for Linux is not installed.";
        let wide: Vec<u8> = absent.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(text(&wide), absent);
        for answer in [
            "",
            "theorem depends on axioms: []\n",
            "pr00fview-check done 0 9 0\nshort",
            "pr00fview-check done 0 2 0\nlonger",
            "pr00fview-check done 0 0\n",
            "pr00fview-check done x 0 0\n",
            "pr00fview-check other 0 0 0\n",
            "pr00fview-check done 0 0 0",
        ] {
            assert!(parse(answer.as_bytes()).is_none(), "{answer}");
        }
        // One that is whole counts only when the script also ended well.
        let mut liar = shell();
        liar.args(["-c", "printf 'pr00fview-check done 0 0 0\\n'; exit 1"]);
        assert!(
            run(liar, "/", &[], None)
                .unwrap_err()
                .contains("did not run")
        );
    }

    #[test]
    fn scripts_with_windows_line_endings_are_refused_with_the_reason() {
        let files = [(CHECK_SCRIPT.to_owned(), b"#!/bin/sh\r\ntrue\r\n".to_vec())];
        let error = run(shell(), "/", &files, None).unwrap_err();
        assert!(error.contains("CRLF"), "{error}");
    }
}
