//! Declaring commands, queueing the approved ones and stopping them. Nothing here approves:
//! the approval is a window's message, which the service cannot tell from that of another
//! program of the user.
use super::{Env, Error, ask_needing, done};
use crate::terminal::wire::decode_entries;
use pr00fview_core::{domain::commands::Kind, ports::terminal::CommandEntry};
use serde_json::{Value, json};
use std::path::Path;

fn command(env: &Env, needs: Option<&str>, mut question: Value) -> Result<Value, Error> {
    let question = |from| {
        question["from"] = json!(from);
        question
    };
    let (_, answer) = ask_needing(env, needs, question, "command")?;
    if let Some(hint) = answer["reuse"].as_str() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, hint.to_owned()).into());
    }
    done(&answer)?;
    Ok(answer)
}

fn id(answer: &Value) -> Result<u64, Error> {
    answer["id"].as_u64().ok_or(Error::Unsupported)
}

/// Declares what `label` is in `folder`; it runs only once the user approved it.
pub fn declare(
    env: &Env,
    folder: &Path,
    label: &str,
    line: &str,
    overrides: bool,
    kind: Option<Kind>,
) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "declare", "folder": folder.to_string_lossy(),
        "label": label, "command": line, "overrides": overrides,
        "kind": kind.map(Kind::name),
    });
    id(&command(env, kind.map(|_| "command_kinds"), question)?)
}

/// Requests separate approval for a base that accepts arbitrary literal arguments.
pub fn declare_with_args(
    env: &Env,
    folder: &Path,
    label: &str,
    line: &str,
    overrides: bool,
    kind: Option<Kind>,
) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "declare_args", "folder": folder.to_string_lossy(),
        "label": label, "command": line, "overrides": overrides,
        "kind": kind.map(Kind::name),
    });
    id(&command(env, Some("command_args"), question)?)
}

/// Queue a single shell line. Approval, if needed, belongs only to this request.
pub fn command_once(env: &Env, folder: &Path, line: &str) -> Result<u64, Error> {
    let question = json!({"do": "command", "what": "once", "folder": folder.to_string_lossy(), "command": line});
    id(&command(env, Some("command_once"), question)?)
}

/// Poll a transient request without exposing it in the saved command list.
pub fn once_status(env: &Env, id: u64) -> Result<Vec<CommandEntry>, Error> {
    let question = json!({"do": "command", "what": "once_status", "id": id});
    let answer = command(env, Some("command_once"), question)?;
    Ok(decode_entries(&answer["entries"]))
}

/// Queues the approved command of `label` in `folder`.
pub fn run_command(env: &Env, folder: &Path, label: &str) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "run", "folder": folder.to_string_lossy(), "label": label,
    });
    id(&command(env, None, question)?)
}

/// Sends literal arguments only to services that understand them.
pub fn run_command_with_args(
    env: &Env,
    folder: &Path,
    label: &str,
    args: &[String],
) -> Result<u64, Error> {
    let question = json!({
        "do": "command", "what": "run_args", "args": args, "folder": folder.to_string_lossy(), "label": label,
    });
    id(&command(env, Some("command_args"), question)?)
}

/// Prunes the commands declared in `folder`, which was removed; nothing is while it is
/// there. How many were pruned, and how many queued or running ones were kept.
pub fn forget_commands(env: &Env, folder: &Path) -> Result<(u64, u64), Error> {
    let question = json!({
        "do": "command", "what": "forget", "folder": folder.to_string_lossy(),
    });
    let answer = command(env, Some("command_forget"), question)?;
    let count = |name: &str| answer[name].as_u64().ok_or(Error::Unsupported);
    Ok((count("forgotten")?, count("kept")?))
}

/// Stops a command this terminal, or one of its workers, asked for.
pub fn stop_command(env: &Env, id: u64) -> Result<(), Error> {
    command(
        env,
        None,
        json!({"do": "command", "what": "stop", "id": id}),
    )
    .map(drop)
}

/// Every declared command and what it is doing.
pub fn listed(env: &Env) -> Result<Vec<CommandEntry>, Error> {
    let answer = command(env, None, json!({"do": "command", "what": "list"}))?;
    Ok(decode_entries(&answer["entries"]))
}

/// [`listed`], and what `folder` can run by the yes given in another worktree of its
/// repository, with number 0: it is declared there when it first runs.
pub fn listed_in(env: &Env, folder: &Path) -> Result<Vec<CommandEntry>, Error> {
    let question = json!({"do": "command", "what": "list", "folder": folder.to_string_lossy()});
    let answer = command(env, None, question)?;
    Ok(decode_entries(&answer["entries"]))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::terminal::{endpoint, wire};

    #[test]
    fn a_service_from_before_categories_is_not_given_one_to_ignore() {
        unsupported(|env| declare(env, Path::new("/w"), "dev", "d", false, Some(Kind::Run)));
    }

    #[test]
    fn older_services_never_receive_a_reusable_base_or_drop_arguments() {
        unsupported(|env| declare_with_args(env, Path::new("/w"), "dev", "d", false, None));
        unsupported(|env| command_once(env, Path::new("/w"), "echo hi"));
        unsupported(|env| run_command_with_args(env, Path::new("/w"), "dev", &["".into()]));
    }

    fn unsupported(request: impl FnOnce(&Env) -> Result<u64, Error>) {
        let runtime = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("XDG_RUNTIME_DIR".into(), runtime.path().into()),
            ("PR00FVIEW_TERMINAL".into(), "1:list".into()),
        ]);
        let (mut listener, _serving) = endpoint::listen(&env).unwrap().unwrap();
        let service = std::thread::spawn(move || {
            let mut client = listener.accept().unwrap();
            wire::read_frame(&mut client).unwrap();
            wire::write_frame(&mut client, &json!({"welcome": wire::VERSION})).unwrap();
            wire::read_frame(&mut client).is_ok()
        });
        let done = request(&env);
        assert!(matches!(done, Err(Error::Unsupported)), "{done:?}");
        assert!(!service.join().unwrap(), "it was declared anyway");
    }
}
