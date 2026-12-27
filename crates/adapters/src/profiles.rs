//! The agent profiles the user writes in `profiles.json`, and the one selected.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use pr00fview_core::domain::{
    agent::Agent,
    profile::{self, Profile, SELECTED_PREFERENCE as SELECTED, Setup, Tuning},
};
use serde_json::Value;

use crate::preferences::{config_dir, write_atomic};

/// Offered the first time the file is edited. No model is named, as what is offered
/// changes with each agent and account.
const EXAMPLE: &str = r#"{
  "profiles": [
    {
      "name": "Claude",
      "orchestrator": { "agent": "claude" },
      "workers": { "agent": "claude" }
    },
    {
      "name": "Codex",
      "orchestrator": { "agent": "codex" },
      "workers": { "agent": "codex" }
    },
    {
      "name": "Mixed",
      "orchestrator": { "agent": "claude" },
      "workers": { "agent": "codex" }
    }
  ]
}
"#;

fn file_in(config: &Path) -> PathBuf {
    config.join("pr00fview/profiles.json")
}

/// The profiles of the user, none without a file. Blocking.
pub fn load() -> io::Result<Vec<Profile>> {
    load_in(&config_dir()?)
}

fn load_in(config: &Path) -> io::Result<Vec<Profile>> {
    match fs::read_to_string(file_in(config)) {
        Ok(text) => parse(&text).map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The selected profile, none when none is chosen. A chosen one that cannot be read or is
/// no longer in the file is an error, never silently another. Blocking.
pub fn active() -> io::Result<Option<Profile>> {
    active_in(&config_dir()?)
}

fn active_in(config: &Path) -> io::Result<Option<Profile>> {
    let stored = match fs::read_to_string(config.join("pr00fview").join(SELECTED)) {
        Ok(stored) if !stored.trim().is_empty() => stored,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    profile::selected(&load_in(config)?, &stored)
        .cloned()
        .map(Some)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The file to edit, written with examples when there is none. Blocking.
pub fn file() -> io::Result<PathBuf> {
    file_with_examples(&config_dir()?)
}

fn file_with_examples(config: &Path) -> io::Result<PathBuf> {
    let file = file_in(config);
    if !file.try_exists()? {
        write_atomic(&file, EXAMPLE.as_bytes())?;
    }
    Ok(file)
}

fn parse(text: &str) -> Result<Vec<Profile>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = value["profiles"]
        .as_array()
        .ok_or("\"profiles\" must be a list")?;
    let mut profiles: Vec<Profile> = Vec::new();
    for entry in list {
        let name = entry["name"].as_str().map(str::trim).unwrap_or_default();
        if name.is_empty() {
            return Err("every profile needs a \"name\"".into());
        }
        if profiles.iter().any(|p| p.name == name) {
            return Err(format!("two profiles are named {name}"));
        }
        let role = |key: &str| role(&entry[key]).map_err(|why| format!("{name}, {key}: {why}"));
        profiles.push(Profile {
            name: name.into(),
            orchestrator: role("orchestrator")?,
            workers: role("workers")?,
        });
    }
    Ok(profiles)
}

fn role(value: &Value) -> Result<Setup, String> {
    let command = value["agent"].as_str().ok_or("needs an \"agent\"")?;
    let agent = Agent::from_command(command).ok_or_else(|| format!("unknown agent {command}"))?;
    let text = |key: &str| match &value[key] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone()).filter(|t| !t.is_empty())),
        _ => Err(format!("\"{key}\" must be text")),
    };
    Ok(Setup {
        agent,
        tuning: Tuning {
            model: text("model")?,
            effort: text("effort")?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_names_an_agent_and_optionally_its_model_and_effort() {
        let profiles = parse(
            r#"{"profiles":[{"name":"Cheap",
                "orchestrator":{"agent":"claude","model":"opus","effort":"high"},
                "workers":{"agent":"codex"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            profiles[0].orchestrator.tuning.model.as_deref(),
            Some("opus")
        );
        assert_eq!(
            profiles[0].orchestrator.tuning.effort.as_deref(),
            Some("high")
        );
        assert_eq!(profiles[0].workers, Setup::plain(Agent::Codex));
    }

    #[test]
    fn a_profile_file_that_is_wrong_says_why() {
        for (text, why) in [
            ("{", "EOF"),
            ("{}", "profiles"),
            (r#"{"profiles":[{}]}"#, "name"),
            (
                r#"{"profiles":[{"name":"a","orchestrator":{"agent":"nope"}}]}"#,
                "unknown agent nope",
            ),
        ] {
            let error = parse(text).unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn the_profile_file_starts_with_examples_and_is_never_replaced() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        assert!(load_in(config).unwrap().is_empty());
        let file = file_with_examples(config).unwrap();
        let names: Vec<_> = load_in(config)
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Claude", "Codex", "Mixed"]);
        assert!(active_in(config).unwrap().is_none());
        fs::write(config.join("pr00fview").join(SELECTED), "Mixed\n").unwrap();
        assert_eq!(
            active_in(config).unwrap().unwrap().workers.agent,
            Agent::Codex
        );
        for broken in ["{", "{\"profiles\":[]}"] {
            fs::write(&file, broken).unwrap();
            assert!(active_in(config).is_err(), "{broken}");
        }
        fs::write(&file, "{\"profiles\":[]}").unwrap();
        file_with_examples(config).unwrap();
        assert!(load_in(config).unwrap().is_empty());
    }
}
