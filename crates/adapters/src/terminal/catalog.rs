//! The models each agent announced last, kept so they can be offered without running it.

use crate::{
    platform::{self, Folder},
    preferences::write_private,
};
use pr00fview_core::domain::{agent::Agent, session::Model};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn file_in(state: &Path, agent: Agent) -> PathBuf {
    state
        .join("pr00fview/agent-models")
        .join(format!("{}.json", agent.command()))
}

/// What `agent` announced last, read from the user's state folder `state`; empty when it
/// never did. Blocking.
pub fn agent_models_in(state: &Path, agent: Agent) -> io::Result<Vec<Model>> {
    let text = match fs::read(file_in(state, agent)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let value: Value = serde_json::from_slice(&text)?;
    let models = value
        .as_array()
        .and_then(|models| models.iter().map(decode).collect::<Option<Vec<_>>>());
    models.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Not a model catalog"))
}

/// What `agent` announced last; empty when it never did. Blocking.
pub fn agent_models(agent: Agent) -> io::Result<Vec<Model>> {
    agent_models_in(&state()?, agent)
}

fn state() -> io::Result<PathBuf> {
    platform::folder(Folder::State).ok_or_else(|| io::Error::other("No user state directory"))
}

fn decode(value: &Value) -> Option<Model> {
    Some(Model {
        id: value["id"].as_str()?.into(),
        name: value["name"].as_str()?.into(),
        efforts: value["efforts"]
            .as_array()?
            .iter()
            .map(|effort| effort.as_str().map(String::from))
            .collect::<Option<_>>()?,
    })
}

/// Keeps what `agent` announced. An empty catalog says nothing. A catalog that cannot be
/// kept is only offered later.
pub(super) fn keep(agent: Agent, models: &[Model]) {
    let _ = state().and_then(|state| keep_in(&state, agent, models));
}

fn keep_in(state: &Path, agent: Agent, models: &[Model]) -> io::Result<()> {
    if models.is_empty() {
        return Ok(());
    }
    let kept = agent_models_in(state, agent).unwrap_or_default();
    let mut models = models.to_vec();
    // These list the levels of the model in use only.
    if matches!(agent, Agent::OpenCode | Agent::Antigravity) {
        for model in models.iter_mut().filter(|model| model.efforts.is_empty()) {
            if let Some(known) = kept.iter().find(|known| known.id == model.id) {
                model.efforts.clone_from(&known.efforts);
            }
        }
    }
    if models == kept {
        return Ok(());
    }
    let value: Vec<_> = models
        .iter()
        .map(|m| json!({"id": m.id, "name": m.name, "efforts": m.efforts}))
        .collect();
    write_private(&file_in(state, agent), &serde_json::to_vec(&value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, efforts: &[&str]) -> Model {
        Model {
            id: id.into(),
            name: id.to_uppercase(),
            efforts: efforts.iter().map(|&e| e.into()).collect(),
        }
    }

    #[test]
    fn the_levels_seen_of_a_model_stay_while_another_is_in_use() {
        let state = tempfile::tempdir().unwrap();
        let state = state.path();
        let first = [model("a", &["low"]), model("b", &[])];
        let second = [model("a", &[]), model("b", &["high"])];
        for (agent, a) in [(Agent::OpenCode, &["low"][..]), (Agent::Codex, &[])] {
            keep_in(state, agent, &first).unwrap();
            keep_in(state, agent, &second).unwrap();
            keep_in(state, agent, &[]).unwrap();
            let kept = agent_models_in(state, agent).unwrap();
            assert_eq!(kept, [model("a", a), model("b", &["high"])]);
        }
    }
}
