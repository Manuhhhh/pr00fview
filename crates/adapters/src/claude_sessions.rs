//! The conversations Claude Code saved for a folder, to list them and show one again when it is
//! continued. They are only read.
use pr00fview_core::domain::session::{Happened, Past, ToolState};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Conversations listed, newest first.
const LISTED: usize = 30;
/// Read at each end of a file to name its conversation.
const PEEK: u64 = 64 * 1024;
/// Read of the end of a conversation to show it again.
const HISTORY: u64 = 4 * 1024 * 1024;

/// Where Claude Code keeps what it says in `folder`, under its configuration folder `config`.
fn place(config: &Path, folder: &Path) -> PathBuf {
    // Claude Code names it after the folder without links.
    #[cfg(unix)]
    let folder = &folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    let name: String = folder
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    config.join("projects").join(name)
}

/// The configuration folder of Claude Code in the environment `var` reads.
pub fn config_folder(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| {
        let home = var("HOME").or_else(|| var("USERPROFILE"))?;
        Some(PathBuf::from(home).join(".claude"))
    })
}

/// The whole lines in the `length` bytes from `start`.
fn lines(file: &mut File, start: u64, length: u64) -> Vec<Value> {
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err()
        || file.take(length).read_to_end(&mut bytes).is_err()
    {
        return Vec::new();
    }
    // A line cut at either end does not read as JSON and is left out.
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect()
}

/// What the user typed, when this line holds that and not what the program added.
fn prompt(line: &Value) -> Option<String> {
    // What the program wrote in the user's place is not theirs.
    let added = [
        "isMeta",
        "isSidechain",
        "isCompactSummary",
        "isVisibleInTranscriptOnly",
    ];
    if line["type"] != "user" || added.iter().any(|flag| line[*flag] == true) {
        return None;
    }
    let content = &line["message"]["content"];
    let text = match content.as_str() {
        Some(text) => text.to_owned(),
        None => content
            .as_array()?
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let said = text.trim_start();
    if said.starts_with("<command-") {
        return command(&text);
    }
    // Notices are written as tags.
    let typed =
        !said.is_empty() && !said.starts_with('<') && !said.starts_with("[Request interrupted");
    typed.then_some(text)
}

/// A slash command as it was typed, from the tags it is written with.
fn command(text: &str) -> Option<String> {
    let tagged = |tag: &str| {
        let (_, rest) = text.split_once(&format!("<{tag}>"))?;
        Some(rest.split_once(&format!("</{tag}>"))?.0.trim())
    };
    let name = tagged("command-name").filter(|name| name.starts_with('/'))?;
    let typed = format!("{name} {}", tagged("command-args").unwrap_or_default());
    Some(typed.trim_end().to_owned())
}

fn title(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let end = lines(&mut file, size.saturating_sub(PEEK), PEEK);
    let named = end.iter().rev().find_map(|line| line["aiTitle"].as_str());
    // Further in when it starts with something long, such as a picture.
    let first = || {
        let near = lines(&mut file, 0, PEEK).iter().find_map(prompt);
        near.or_else(|| lines(&mut file, 0, HISTORY).iter().find_map(prompt))
    };
    named.map(String::from).or_else(first).map(|title| {
        let line = title.split_whitespace().collect::<Vec<_>>().join(" ");
        line.chars().take(120).collect()
    })
}

/// The conversations of `folder`, the last one used first. One where nothing was typed is
/// not listed.
pub fn list(config: &Path, folder: &Path) -> Vec<Past> {
    let Ok(files) = fs::read_dir(place(config, folder)) else {
        return Vec::new();
    };
    let mut found: Vec<_> = files
        .filter_map(Result::ok)
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
        .collect();
    found.sort_by_key(|(used, _)| std::cmp::Reverse(*used));
    found
        .into_iter()
        .filter_map(|(_, path)| {
            Some(Past {
                id: path.file_stem()?.to_str()?.to_owned(),
                title: title(&path)?,
            })
        })
        .take(LISTED)
        .collect()
}

/// The conversations of `folder` for this user.
pub fn for_user(folder: &Path) -> Vec<Past> {
    let config = config_folder(|key| std::env::var_os(key));
    config.map_or_else(Vec::new, |config| list(&config, folder))
}

/// What was said in the conversation `id` of `folder`, as its agent would report it.
///
/// What was rewound is left out. Each prompt is followed by its checkpoint, where known,
/// and the checkpoint of the next one is returned with it.
/// With `upto`, nothing after that line is told: it was rewound.
pub fn history(
    config: &Path,
    folder: &Path,
    id: &str,
    upto: Option<&str>,
) -> (Vec<Happened>, Option<String>) {
    // The id names a file of the folder and nothing else.
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Default::default();
    }
    let path = place(config, folder).join(format!("{id}.jsonl"));
    let Ok(mut file) = File::open(path) else {
        return Default::default();
    };
    let size = file.metadata().map_or(0, |m| m.len());
    let mut told = Vec::new();
    // Before the first prompt of the whole file there is nothing: it is the empty point.
    let mut point = (size <= HISTORY).then(String::new);
    // By the id of each line, what was told and the point right after it.
    let mut after: HashMap<String, (usize, Option<String>)> = HashMap::new();
    let mut reached = false;
    for line in lines(&mut file, size.saturating_sub(HISTORY), HISTORY) {
        if reached {
            break;
        }
        reached = upto.is_some() && line["uuid"].as_str() == upto;
        let prompted = (line["type"] == "user" && line["isSidechain"] != true)
            .then(|| prompt(&line))
            .flatten();
        // A prompt that does not follow the last line was written after a rewind, which
        // dropped all that came after the line it does follow.
        let parent = line["parentUuid"].as_str().filter(|_| prompted.is_some());
        if let Some((kept, then)) = parent.and_then(|parent| after.get(parent)) {
            told.truncate(*kept);
            point.clone_from(then);
        }
        if let Some(uuid) = line["uuid"].as_str()
            && line["type"] == "assistant"
            && line["isSidechain"] != true
        {
            point = Some(uuid.into());
        }
        let id = line["uuid"].as_str().map(String::from);
        let mut keep = |told: &Vec<Happened>, point: &Option<String>| {
            if let Some(id) = &id {
                after.insert(id.clone(), (told.len(), point.clone()));
            }
        };
        if let Some(text) = prompted {
            told.push(Happened::Recalled(text));
            told.extend(point.take().map(Happened::Checkpoint));
            keep(&told, &point);
            continue;
        }
        // Other lines, such as `api-request-blob`, repeat earlier calls without their results.
        if line["isSidechain"] == true || !(line["type"] == "user" || line["type"] == "assistant") {
            keep(&told, &point);
            continue;
        }
        let message = &line["message"];
        for block in message["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") if line["type"] == "assistant" => told.push(Happened::Said {
                    message: message["id"].as_str().unwrap_or_default().into(),
                    text: block["text"].as_str().unwrap_or_default().into(),
                }),
                Some("tool_use") => told.extend(block["id"].as_str().map(|id| {
                    Happened::Tool {
                        id: id.into(),
                        title: (block["name"].as_str())
                            .map(|name| crate::acp::native::claude::called(name, &block["input"])),
                        // Until its result is read it did not end.
                        state: Some(ToolState::Failed),
                    }
                })),
                Some("tool_result") => {
                    told.extend(block["tool_use_id"].as_str().map(|id| Happened::Tool {
                        id: id.into(),
                        title: None,
                        state: Some(match block["is_error"] == true {
                            true => ToolState::Failed,
                            false => ToolState::Done,
                        }),
                    }))
                }
                _ => {}
            }
        }
        keep(&told, &point);
    }
    (told, point)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_conversation_is_listed_by_its_title_and_told_again() {
        let config = std::env::temp_dir().join(format!("pr00fview-past-{}", std::process::id()));
        let folder = Path::new("/w/my.app");
        let kept = place(&config, folder);
        assert!(kept.ends_with("projects/-w-my-app"));
        fs::create_dir_all(&kept).unwrap();
        let said = [
            r#"{"type":"user","isMeta":true,"message":{"content":"hidden"}}"#,
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"Summary"}}"#,
            r#"{"type":"user","message":{"content":"[Request interrupted by user]"}}"#,
            r#"{"type":"user","message":{"content":"<system-reminder>x</system-reminder>"}}"#,
            r#"{"type":"user","message":{"content":"Fix  the\nbug"}}"#,
            r#"{"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"On it"},{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t"}]}}"#,
            // A copy of an earlier request, which Claude Code also saves.
            r#"{"type":"api-request-blob","message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"user","message":{"content":"<command-name>/review</command-name><command-args>this</command-args>"}}"#,
        ]
        .join("\n");
        fs::write(kept.join("one.jsonl"), &said).unwrap();
        fs::write(kept.join("empty.jsonl"), "{}").unwrap();
        let listed = list(&config, folder);
        let (told, _) = history(&config, folder, "one", None);
        let (outside, _) = history(&config, folder, "../one", None);
        fs::remove_dir_all(&config).unwrap();
        assert_eq!(
            listed,
            [Past {
                id: "one".into(),
                title: "Fix the bug".into()
            }]
        );
        assert_eq!(told[0], Happened::Recalled("Fix  the\nbug".into()));
        assert_eq!(told[1], Happened::Checkpoint(String::new()));
        assert!(matches!(&told[2], Happened::Said { text, .. } if text == "On it"));
        assert_eq!(
            told.last(),
            Some(&Happened::Recalled("/review this".into()))
        );
        assert!(matches!(
            told.get(told.len() - 2),
            Some(Happened::Tool {
                state: Some(ToolState::Done),
                ..
            })
        ));
        assert!(matches!(&told[3], Happened::Tool { title: Some(t), .. } if t == "Bash · ls"));
        assert!(outside.is_empty());
    }

    #[test]
    fn a_rewound_branch_is_not_told_again_and_each_prompt_has_its_checkpoint() {
        let config = std::env::temp_dir().join(format!("pr00fview-rewound-{}", std::process::id()));
        let folder = Path::new("/w/app");
        let kept = place(&config, folder);
        fs::create_dir_all(&kept).unwrap();
        let user = |id: &str, parent: &str, text: &str| {
            serde_json::json!({"type":"user","uuid":id,"parentUuid":parent,
                "message":{"content":text}})
            .to_string()
        };
        let reply = |id: &str, parent: &str| {
            serde_json::json!({"type":"assistant","uuid":id,"parentUuid":parent,
                "message":{"id":id,"content":[{"type":"text","text":id}]}})
            .to_string()
        };
        let said = [
            user("u1", "", "one"),
            reply("a1", "u1"),
            r#"{"type":"attachment","uuid":"x1","parentUuid":"a1"}"#.into(),
            user("u2", "x1", "two"),
            reply("a2", "u2"),
            // Written after going back to before "two".
            user("u3", "a1", "three"),
            reply("a3", "u3"),
        ]
        .join("\n");
        fs::write(kept.join("one.jsonl"), said).unwrap();
        let told = history(&config, folder, "one", None);
        fs::remove_dir_all(&config).unwrap();
        let message = |id: &str| Happened::Said {
            message: id.into(),
            text: id.into(),
        };
        let expected = vec![
            Happened::Recalled("one".into()),
            Happened::Checkpoint(String::new()),
            message("a1"),
            Happened::Recalled("three".into()),
            Happened::Checkpoint("a1".into()),
            message("a3"),
        ];
        assert_eq!(told, (expected, Some("a3".into())));
    }
}
