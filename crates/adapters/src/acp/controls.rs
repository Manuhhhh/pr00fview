//! ACP advertises the effort selector for the active model. A model change can
//! replace that selector (including its id), or remove it altogether.
use super::{Happened, Tell, UntypedMessage, Value, json, text};
use agent_client_protocol::{
    Agent,
    v1::{ConnectionTo, schema::SessionId},
};
use pr00fview_core::domain::session::{Model, Slash};
use std::sync::{Mutex, PoisonError};

#[derive(Default)]
pub(super) struct Controls {
    commands: Vec<Slash>,
    model: Option<Selector>,
    effort: Option<Selector>,
    /// Only an explicit choice can carry over to another model.
    chosen_effort: Option<String>,
    opened: bool,
}

struct Selector {
    /// Only the legacy models list has no config id.
    config: Option<String>,
    current: Option<String>,
    choices: Vec<(String, String)>,
}

fn id(value: &Value) -> Option<String> {
    text(value).filter(|s| !s.trim().is_empty())
}

impl Selector {
    fn read(option: &Value, legacy: bool) -> Option<Self> {
        let (config, current, choices, key) = if legacy {
            (None, "currentModelId", "availableModels", "modelId")
        } else {
            (Some(id(&option["id"])?), "currentValue", "options", "value")
        };
        let mut values = Vec::new();
        for entry in option[choices].as_array()? {
            // ACP select options can be flat or grouped by provider.
            let group = entry["options"].as_array().map(Vec::as_slice);
            for item in group.unwrap_or(std::slice::from_ref(entry)) {
                if let Some(value) = id(&item[key]) {
                    let name = id(&item["name"]).unwrap_or_else(|| value.clone());
                    values.push((value, name));
                }
            }
        }
        (!values.is_empty()).then(|| Self {
            config,
            current: id(&option[current]),
            choices: values,
        })
    }

    fn offers(&self, value: &str) -> bool {
        self.choices.iter().any(|(id, _)| id == value)
    }
}

impl Controls {
    pub(super) fn open(&mut self, response: &Value, tell: &Tell) {
        // Commands can arrive before session/new has returned. Publish both
        // halves together so the service can restore preferences before Ready.
        if let Some(options) = response["configOptions"].as_array() {
            self.configure(options);
        }
        if self.model.is_none() {
            self.model = Selector::read(&response["models"], true);
        }
        self.opened = true;
        if self.model.is_some() || self.effort.is_some() || !self.commands.is_empty() {
            self.publish(tell, self.effort.is_some());
        }
    }

    pub(super) fn update(&mut self, update: &Value, tell: &Tell) {
        let config = match update["sessionUpdate"].as_str() {
            Some("available_commands_update") => {
                let Some(commands) = update["availableCommands"].as_array() else {
                    return;
                };
                self.commands = commands
                    .iter()
                    .filter_map(|command| {
                        Some(Slash {
                            name: id(&command["name"])?,
                            about: text(&command["description"]).unwrap_or_default(),
                        })
                    })
                    .collect();
                false
            }
            Some("config_option_update") => {
                let Some(options) = update["configOptions"].as_array() else {
                    return;
                };
                self.configure(options);
                true
            }
            _ => return,
        };
        if self.opened {
            self.publish(tell, config);
        }
    }

    fn configure(&mut self, options: &[Value]) {
        // Each config snapshot is complete. Legacy models are independent.
        if self.model.as_ref().is_some_and(|m| m.config.is_some()) {
            self.model = None;
        }
        self.effort = None;
        for option in options.iter().filter(|o| o["type"] == "select") {
            let kind = option["category"]
                .as_str()
                .or_else(|| option["id"].as_str());
            match kind {
                Some("model") => {
                    if let Some(model) = Selector::read(option, false) {
                        self.model = Some(model);
                    }
                }
                Some("thought_level" | "effort" | "reasoning_effort") => {
                    self.effort = Selector::read(option, false);
                }
                _ => {}
            }
        }
    }

    fn publish(&self, tell: &Tell, report_effort: bool) {
        let mut models = Vec::new();
        if let Some(selector) = &self.model {
            for (id, name) in &selector.choices {
                let mut model = Model {
                    id: id.clone(),
                    name: name.clone(),
                    efforts: Vec::new(),
                };
                if selector.current.as_ref() == Some(id) {
                    if let Some(effort) = &self.effort {
                        model.efforts = effort.choices.iter().map(|(v, _)| v.clone()).collect();
                    }
                    models.insert(0, model);
                } else {
                    models.push(model);
                }
            }
        }
        tell(Happened::Catalog {
            commands: self.commands.clone(),
            models,
        });
        if report_effort {
            tell(Happened::Effort(self.effort.as_ref().and_then(|s| {
                s.current.clone().filter(|value| s.offers(value))
            })));
        }
    }
}

#[derive(Clone, Copy)]
enum Setting {
    Model,
    Effort,
}

impl Setting {
    fn selector(self, controls: &Controls) -> Option<&Selector> {
        match self {
            Self::Model => controls.model.as_ref(),
            Self::Effort => controls.effort.as_ref(),
        }
    }

    async fn set(
        self,
        cx: &ConnectionTo<Agent>,
        session: &SessionId,
        controls: &Mutex<Controls>,
        value: &str,
        tell: &Tell,
    ) -> Result<(), String> {
        let label = match self {
            Self::Model => "model",
            Self::Effort => "effort",
        };
        let lock = || controls.lock().unwrap_or_else(PoisonError::into_inner);
        let config = {
            let state = lock();
            let Some(selector) = self.selector(&state).filter(|s| s.offers(value)) else {
                return Err(format!("The agent does not offer {label} {value}"));
            };
            if selector.current.as_deref() == Some(value) {
                if matches!(self, Self::Effort) {
                    tell(Happened::Effort(Some(value.into())));
                }
                return Ok(());
            }
            selector.config.clone()
        };
        let request = match &config {
            Some(key) => UntypedMessage::new(
                "session/set_config_option",
                json!({"sessionId":session,"configId":key,"value":value}),
            ),
            None => UntypedMessage::new(
                "session/set_model",
                json!({"sessionId":session,"modelId":value}),
            ),
        }
        .map_err(|error| error.to_string())?;
        let result = cx
            .send_request(request)
            .block_task()
            .await
            .map_err(|error| format!("Could not set {label} {value}: {}", error.message))?;
        let mut state = lock();
        if let Some(options) = result["configOptions"].as_array() {
            state.configure(options);
            state.publish(tell, true);
        } else if config.is_none() && result.is_object() {
            // session/set_model acknowledges with an empty object. The old
            // effort selector says nothing about the model just selected.
            if let Some(model) = &mut state.model {
                model.current = Some(value.into());
            }
            let cleared = state.effort.take().is_some();
            state.publish(tell, cleared);
        }
        if self.selector(&state).and_then(|s| s.current.as_deref()) != Some(value) {
            return Err(format!("The agent did not confirm {label} {value}"));
        }
        Ok(())
    }
}

/// Called between turns. Await each change before the next prompt, and
/// validate the effort against the model the agent actually accepted.
pub(super) async fn tune(
    cx: &ConnectionTo<Agent>,
    session: &SessionId,
    controls: &Mutex<Controls>,
    model: Option<String>,
    effort: Option<String>,
    tell: &Tell,
) {
    let lock = || controls.lock().unwrap_or_else(PoisonError::into_inner);
    if model.is_none() && effort.is_none() {
        return;
    }
    let previous = {
        let state = lock();
        state
            .chosen_effort
            .clone()
            .filter(|value| state.effort.as_ref().and_then(|s| s.current.as_ref()) == Some(value))
    };
    if let Some(model) = model
        && let Err(why) = Setting::Model
            .set(cx, session, controls, &model, tell)
            .await
    {
        tell(Happened::Refused {
            model: true,
            effort: effort.is_some(),
            why,
        });
        return;
    }
    let effort = effort.or_else(|| {
        previous.filter(|value| lock().effort.as_ref().is_some_and(|s| s.offers(value)))
    });
    lock().chosen_effort = None;
    if let Some(effort) = effort {
        match Setting::Effort
            .set(cx, session, controls, &effort, tell)
            .await
        {
            Ok(()) => lock().chosen_effort = Some(effort),
            Err(why) => {
                tell(Happened::Refused {
                    model: false,
                    effort: true,
                    why,
                });
            }
        }
    }
}
