//! Integrated agents on the wire.

use pr00fview_core::{
    domain::agent::Agent,
    domain::session::{Ask, Choice, Conversation, Entry, Phase, ToolState},
    ports::terminal::AgentCommand,
};
use serde_json::{Value, json};

pub(super) fn encode_action(action: &AgentCommand) -> Option<Value> {
    Some(match action {
        AgentCommand::Start { tab, cwd } => {
            json!({"do": "agent", "act": "start", "tab": tab, "cwd": cwd.to_str()?})
        }
        AgentCommand::StartProfile {
            tab,
            cwd,
            agent,
            first,
        } => {
            let mut value = json!({"do":"agent", "act":"start-profile", "tab":tab,
                                   "cwd":cwd.to_str()?, "profile":agent.command()});
            if let Some(text) = first {
                value["first"] = text.as_str().into();
            }
            value
        }
        AgentCommand::Prompt { tab, text } => {
            json!({"do": "agent", "act": "prompt", "tab": tab, "text": text})
        }
        AgentCommand::Answer { tab, ask, choice } => {
            json!({"do": "agent", "act": "answer", "tab": tab, "ask": ask, "choice": choice})
        }
        AgentCommand::Cancel { tab } => json!({"do": "agent", "act": "cancel", "tab": tab}),
    })
}

pub(super) fn decode_action(value: &Value) -> Option<AgentCommand> {
    let tab = value["tab"].as_u64()?;
    Some(match value["act"].as_str()? {
        "start" => AgentCommand::Start {
            tab,
            cwd: value["cwd"].as_str()?.into(),
        },
        "start-profile" => AgentCommand::StartProfile {
            tab,
            cwd: value["cwd"].as_str()?.into(),
            agent: Agent::from_command(value["profile"].as_str()?)?,
            first: match value.get("first") {
                None => None,
                Some(text) => Some(text.as_str()?.into()),
            },
        },
        "prompt" => AgentCommand::Prompt {
            tab,
            text: value["text"].as_str()?.into(),
        },
        "answer" => AgentCommand::Answer {
            tab,
            ask: value["ask"].as_u64()?,
            choice: value["choice"].as_str()?.into(),
        },
        "cancel" => AgentCommand::Cancel { tab },
        _ => return None,
    })
}

const PHASES: [(Phase, &str); 4] = [
    (Phase::Starting, "starting"),
    (Phase::Ready, "ready"),
    (Phase::Working, "working"),
    (Phase::Over, "over"),
];

const TOOL_STATES: [(ToolState, &str); 4] = [
    (ToolState::Pending, "pending"),
    (ToolState::Running, "running"),
    (ToolState::Done, "done"),
    (ToolState::Failed, "failed"),
];

fn code<T: PartialEq + Copy>(codes: &[(T, &'static str)], of: T) -> &'static str {
    codes.iter().find(|c| c.0 == of).map_or("", |c| c.1)
}

fn read_code<T: Copy>(codes: &[(T, &'static str)], value: &Value) -> Option<T> {
    codes.iter().find(|c| *value == c.1).map(|c| c.0)
}

fn entry(entry: &Entry) -> Value {
    match entry {
        Entry::Prompt(text) => json!({"prompt": text}),
        Entry::Message { id, text } => json!({"message": id, "text": text}),
        Entry::Tool { id, title, state } => {
            json!({"tool": id, "title": title, "state": code(&TOOL_STATES, *state)})
        }
        Entry::Notice(text) => json!({"notice": text}),
    }
}

fn read_entry(value: &Value) -> Option<Entry> {
    let text = |key: &str| value[key].as_str().map(String::from);
    if let Some(prompt) = text("prompt") {
        Some(Entry::Prompt(prompt))
    } else if let Some(id) = text("message") {
        Some(Entry::Message {
            id,
            text: text("text")?,
        })
    } else if let Some(id) = text("tool") {
        Some(Entry::Tool {
            id,
            title: text("title")?,
            state: read_code(&TOOL_STATES, &value["state"])?,
        })
    } else {
        text("notice").map(Entry::Notice)
    }
}

pub(super) fn encode_conversation(tab: u64, conversation: &Conversation) -> Value {
    let asks: Vec<Value> = conversation
        .asks
        .iter()
        .map(|ask| {
            let choices: Vec<Value> = ask
                .choices
                .iter()
                .map(|c| json!([c.id, c.name, c.allows]))
                .collect();
            json!({"id": ask.id, "title": ask.title, "choices": choices})
        })
        .collect();
    json!({
        "is": "conversation", "tab": tab,
        "phase": code(&PHASES, conversation.phase),
        "ran": conversation.ran, "failed": conversation.failed,
        "entries": conversation.entries.iter().map(entry).collect::<Vec<_>>(),
        "asks": asks,
    })
}

fn read_ask(value: &Value) -> Option<Ask> {
    Some(Ask {
        id: value["id"].as_u64()?,
        title: value["title"].as_str()?.into(),
        choices: value["choices"]
            .as_array()?
            .iter()
            .map(|c| {
                Some(Choice {
                    id: c[0].as_str()?.into(),
                    name: c[1].as_str()?.into(),
                    allows: c[2].as_bool()?,
                })
            })
            .collect::<Option<_>>()?,
    })
}

pub(super) fn decode_conversation(value: &Value) -> Option<Conversation> {
    Some(Conversation {
        phase: read_code(&PHASES, &value["phase"])?,
        ran: value["ran"].as_bool()?,
        failed: value["failed"].as_bool()?,
        entries: value["entries"]
            .as_array()?
            .iter()
            .map(read_entry)
            .collect::<Option<_>>()?,
        asks: value["asks"]
            .as_array()?
            .iter()
            .map(read_ask)
            .collect::<Option<_>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrated_profiles_round_trip_and_unknown_programs_are_refused() {
        let mut action = json!({"act":"start-profile", "tab":3, "cwd":"/w", "do":"agent"});
        for profile in ["claude", "codex", "agy", "pi"] {
            action["profile"] = profile.into();
            let decoded = decode_action(&action).expect("known integrated agent");
            assert_eq!(encode_action(&decoded), Some(action.clone()));
        }
        action["profile"] = "/w/untrusted".into();
        assert_eq!(decode_action(&action), None);
    }

    #[test]
    fn actions_and_a_whole_conversation_read_back() {
        for action in [
            AgentCommand::Start {
                tab: 1,
                cwd: "/w".into(),
            },
            AgentCommand::Prompt {
                tab: 1,
                text: "a\nb".into(),
            },
            AgentCommand::Answer {
                tab: 1,
                ask: 2,
                choice: "once".into(),
            },
            AgentCommand::Cancel { tab: 1 },
        ] {
            let sent = encode_action(&action).unwrap();
            assert_eq!(decode_action(&sent), Some(action));
        }
        let conversation = Conversation {
            phase: Phase::Working,
            ran: true,
            failed: false,
            entries: vec![
                Entry::Prompt("p".into()),
                Entry::Message {
                    id: "m".into(),
                    text: "t".into(),
                },
                Entry::Tool {
                    id: "t".into(),
                    title: "write".into(),
                    state: ToolState::Failed,
                },
                Entry::Notice("n".into()),
            ],
            asks: vec![Ask {
                id: 3,
                title: "write".into(),
                choices: vec![Choice {
                    id: "no".into(),
                    name: "Reject".into(),
                    allows: false,
                }],
            }],
        };
        let sent = encode_conversation(4, &conversation);
        assert_eq!(decode_conversation(&sent), Some(conversation));
    }
}
