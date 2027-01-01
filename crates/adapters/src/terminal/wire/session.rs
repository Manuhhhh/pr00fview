//! Integrated agents on the wire.

use pr00fview_core::domain::profile::Tuning;
use pr00fview_core::{
    domain::agent::Agent,
    domain::session::{
        Ask, Choice, Conversation, Entry, Model, Options, Phase, Question, Slash, Subagent,
        ToolState, Usage,
    },
    domain::usage::{Breakdown, Part, Tokens},
    ports::terminal::{AgentCommand, Resume},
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
            tuning,
            resume,
            profile,
        } => {
            let mut value = json!({"do":"agent", "act":"start-profile", "tab":tab,
                                   "cwd":cwd.to_str()?, "profile":agent.command()});
            if let Some(text) = first {
                value["first"] = text.as_str().into();
            }
            if let Some(model) = &tuning.model {
                value["model"] = model.as_str().into();
            }
            if let Some(effort) = &tuning.effort {
                value["effort"] = effort.as_str().into();
            }
            if let Some(resume) = resume {
                value["resume"] = resume.session.as_str().into();
                value["worker"] = resume.worker.into();
            }
            if let Some(profile) = profile {
                value["session_profile"] = profile.as_str().into();
            }
            value
        }
        AgentCommand::Prompt { tab, text } => {
            json!({"do": "agent", "act": "prompt", "tab": tab, "text": text})
        }
        AgentCommand::Answer { tab, ask, choice } => {
            json!({"do": "agent", "act": "answer", "tab": tab, "ask": ask, "choice": choice})
        }
        AgentCommand::Mode { tab, mode } => {
            json!({"do": "agent", "act": "mode", "tab": tab, "mode": mode})
        }
        AgentCommand::Reply { tab, ask, answers } => {
            json!({"do": "agent", "act": "reply", "tab": tab, "ask": ask, "answers": answers})
        }
        AgentCommand::Tune { tab, model, effort } => {
            json!({"do": "agent", "act": "tune", "tab": tab, "model": model, "effort": effort})
        }
        AgentCommand::Background { tab } => {
            json!({"do": "agent", "act": "background", "tab": tab})
        }
        AgentCommand::Cancel { tab } => json!({"do": "agent", "act": "cancel", "tab": tab}),
        AgentCommand::Unqueue { tab, at, text } => {
            json!({"do": "agent", "act": "unqueue", "tab": tab, "at": at, "text": text})
        }
        AgentCommand::Rewind { tab, at } => {
            json!({"do": "agent", "act": "rewind", "tab": tab, "at": at})
        }
        AgentCommand::Reclaim { tab } => {
            json!({"do": "agent", "act": "reclaim", "tab": tab})
        }
        AgentCommand::Restart {
            tab,
            options,
            resume,
        } => json!({"do":"agent", "act":"restart", "tab":tab, "resume":resume,
                    "options":encode_options(options)}),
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
            tuning: Tuning {
                model: value["model"].as_str().map(String::from),
                effort: value["effort"].as_str().map(String::from),
            },
            resume: value["resume"].as_str().map(|session| Resume {
                session: session.into(),
                worker: value["worker"] == true,
            }),
            profile: value["session_profile"].as_str().map(String::from),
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
        "reply" => AgentCommand::Reply {
            tab,
            ask: value["ask"].as_u64()?,
            answers: value["answers"]
                .as_array()?
                .iter()
                .map(|a| a.as_str().map(String::from))
                .collect::<Option<_>>()?,
        },
        "tune" => AgentCommand::Tune {
            tab,
            model: value["model"].as_str().map(String::from),
            effort: value["effort"].as_str().map(String::from),
        },
        "background" => AgentCommand::Background { tab },
        "cancel" => AgentCommand::Cancel { tab },
        "reclaim" => AgentCommand::Reclaim { tab },
        "rewind" => AgentCommand::Rewind {
            tab,
            at: usize::try_from(value["at"].as_u64()?).ok()?,
        },
        "unqueue" => AgentCommand::Unqueue {
            tab,
            at: usize::try_from(value["at"].as_u64()?).ok()?,
            text: value["text"].as_str()?.into(),
        },
        "mode" => AgentCommand::Mode {
            tab,
            mode: value["mode"].as_str()?.into(),
        },
        "restart" => AgentCommand::Restart {
            tab,
            options: read_options(&value["options"]),
            resume: value["resume"].as_str().map(String::from),
        },
        _ => return None,
    })
}

fn encode_tokens(t: Tokens) -> Value {
    json!([t.input, t.cache_read, t.cache_write, t.output, t.reasoning])
}

fn read_tokens(value: &Value) -> Tokens {
    Tokens {
        input: value[0].as_u64(),
        cache_read: value[1].as_u64(),
        cache_write: value[2].as_u64(),
        output: value[3].as_u64(),
        reasoning: value[4].as_u64(),
    }
}

/// Each part goes by its place in [`Part::ALL`]; only new ones are added at its end.
fn encode_breakdown(b: &Breakdown) -> Value {
    let parts = b.parts().iter().filter_map(|(part, tokens)| {
        let at = Part::ALL.iter().position(|p| p == part)?;
        Some(json!([at, tokens]))
    });
    json!([b.window, parts.collect::<Vec<_>>()])
}

fn read_breakdown(value: &Value) -> Option<Breakdown> {
    let window = value[0].as_u64()?;
    let parts = value[1].as_array()?.iter().filter_map(|p| {
        let part = *Part::ALL.get(usize::try_from(p[0].as_u64()?).ok()?)?;
        Some((part, p[1].as_u64()?))
    });
    Some(Breakdown::new(window, parts))
}

fn encode_options(options: &Options) -> Value {
    json!({"model": options.model, "effort": options.effort, "mode": options.mode})
}

fn read_options(value: &Value) -> Options {
    let text = |key: &str| value[key].as_str().map(String::from);
    Options {
        model: text("model"),
        effort: text("effort"),
        mode: text("mode"),
    }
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
        Entry::Tool {
            id,
            title,
            state,
            since,
            took,
        } => json!({"tool": id, "title": title, "state": code(&TOOL_STATES, *state),
            "since": since, "took": took}),
        Entry::Notice(text) => json!({"notice": text}),
        Entry::Compacted { before, after } => json!({"compacted": [before, after]}),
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
    } else if let Some(held) = value["compacted"].as_array() {
        Some(Entry::Compacted {
            before: held.first()?.as_u64()?,
            after: held.get(1)?.as_u64()?,
        })
    } else if let Some(id) = text("tool") {
        Some(Entry::Tool {
            id,
            title: text("title")?,
            state: read_code(&TOOL_STATES, &value["state"])?,
            since: value["since"].as_u64().unwrap_or(0),
            took: value["took"].as_u64(),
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
                .map(|c| json!([c.id, c.name, c.allows, c.lasting]))
                .collect();
            let questions: Vec<Value> = ask
                .questions
                .iter()
                .map(|q| json!([q.text, q.options, q.many]))
                .collect();
            json!({"id": ask.id, "title": ask.title, "choices": choices, "questions": questions})
        })
        .collect();
    json!({
        "is": "conversation", "tab": tab,
        "phase": code(&PHASES, conversation.phase),
        "ran": conversation.ran, "failed": conversation.failed,
        "dropped": conversation.dropped,
        "entries": conversation.entries.iter().map(entry).collect::<Vec<_>>(),
        "asks": asks,
        "session": conversation.session,
        "commands": conversation.commands.iter().map(|c| json!([c.name, c.about])).collect::<Vec<_>>(),
        "models": conversation.models.iter().map(|m| json!([m.id, m.name, m.efforts])).collect::<Vec<_>>(),
        "compacting": conversation.compacting,
        "usage": conversation.usage.map(|u| json!([u.context, u.window, u.cost, u.five_hour, u.weekly, u.five_hour_resets, u.weekly_resets, encode_tokens(u.last), encode_tokens(u.session), u.limit])),
        "breakdown": conversation.breakdown.as_ref().map(encode_breakdown),
        "subagents": conversation.subagents.iter().map(|s| json!([s.id, s.title, s.doing, s.since, s.command])).collect::<Vec<_>>(),
        "effort": conversation.effort,
        "options": encode_options(&conversation.options),
        "queued": conversation.queued,
        "reclaimed": conversation.reclaimed,
        "reclaims": conversation.reclaims,
        "rewinds": conversation.rewinds,
        "since": conversation.since,
        "checkpoints": conversation.checkpoints,
    })
}

fn read_ask(value: &Value) -> Option<Ask> {
    Some(Ask {
        id: value["id"].as_u64()?,
        title: value["title"].as_str()?.into(),
        questions: read_list(&value["questions"], |q| {
            Some(Question {
                text: q[0].as_str()?.into(),
                options: read_list(&q[1], |o| {
                    Some((o[0].as_str()?.into(), o[1].as_str()?.into()))
                }),
                many: q[2].as_bool()?,
            })
        }),
        choices: value["choices"]
            .as_array()?
            .iter()
            .map(|c| {
                Some(Choice {
                    id: c[0].as_str()?.into(),
                    name: c[1].as_str()?.into(),
                    allows: c[2].as_bool()?,
                    lasting: c[3].as_bool().unwrap_or(false),
                })
            })
            .collect::<Option<_>>()?,
    })
}

/// What a service from before does not send is left empty.
fn read_list<T>(value: &Value, read: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(read).collect()
}

pub(super) fn decode_conversation(value: &Value) -> Option<Conversation> {
    Some(Conversation {
        phase: read_code(&PHASES, &value["phase"])?,
        ran: value["ran"].as_bool()?,
        failed: value["failed"].as_bool()?,
        dropped: usize::try_from(value["dropped"].as_u64().unwrap_or(0)).ok()?,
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
        session: value["session"].as_str().map(String::from),
        commands: read_list(&value["commands"], |c| {
            Some(Slash {
                name: c[0].as_str()?.into(),
                about: c[1].as_str()?.into(),
            })
        }),
        models: read_list(&value["models"], |m| {
            Some(Model {
                id: m[0].as_str()?.into(),
                name: m[1].as_str()?.into(),
                efforts: read_list(&m[2], |e| e.as_str().map(String::from)),
            })
        }),
        usage: value["usage"].as_array().and_then(|u| {
            Some(Usage {
                context: u.first()?.as_u64()?,
                window: u.get(1)?.as_u64()?,
                cost: u.get(2)?.as_u64()?,
                five_hour: u.get(3).and_then(Value::as_u64).map(|p| p.min(100) as u8),
                weekly: u.get(4).and_then(Value::as_u64).map(|p| p.min(100) as u8),
                five_hour_resets: u.get(5).and_then(Value::as_u64).unwrap_or(0),
                weekly_resets: u.get(6).and_then(Value::as_u64).unwrap_or(0),
                last: u.get(7).map(read_tokens).unwrap_or_default(),
                session: u.get(8).map(read_tokens).unwrap_or_default(),
                limit: u.get(9).and_then(Value::as_u64).unwrap_or(0),
            })
        }),
        breakdown: read_breakdown(&value["breakdown"]),
        options: read_options(&value["options"]),
        queued: read_list(&value["queued"], |q| q.as_str().map(String::from)),
        since: value["since"].as_u64().unwrap_or(0),
        checkpoints: read_list(&value["checkpoints"], |c| {
            Some((usize::try_from(c[0].as_u64()?).ok()?, c[1].as_str()?.into()))
        }),
        // Only the service takes checkpoints.
        prompted: None,
        reclaimed: read_list(&value["reclaimed"], |q| q.as_str().map(String::from)),
        reclaims: value["reclaims"].as_u64().unwrap_or(0),
        rewinds: value["rewinds"].as_u64().unwrap_or(0),
        // Only the service adds to a turn.
        stopping: false,
        effort: value["effort"].as_str().map(String::from),
        compacting: value["compacting"] == true,
        subagents: read_list(&value["subagents"], |s| {
            Some(Subagent {
                id: s[0].as_str()?.into(),
                title: s[1].as_str()?.into(),
                doing: s[2].as_str()?.into(),
                since: s[3].as_u64()?,
                command: s[4].as_bool().unwrap_or(false),
            })
        }),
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
            AgentCommand::StartProfile {
                tab: 1,
                cwd: "/w".into(),
                agent: Agent::ClaudeCode,
                first: None,
                tuning: Tuning {
                    model: Some("m".into()),
                    effort: Some("high".into()),
                },
                resume: Some(Resume {
                    session: "one".into(),
                    worker: true,
                }),
                profile: Some("Mixed".into()),
            },
            AgentCommand::Reply {
                tab: 1,
                ask: 2,
                answers: vec!["a".into()],
            },
            AgentCommand::Tune {
                tab: 1,
                model: Some("sonnet".into()),
                effort: None,
            },
            AgentCommand::Background { tab: 1 },
            AgentCommand::Reclaim { tab: 1 },
            AgentCommand::Rewind { tab: 1, at: 3 },
            AgentCommand::Unqueue {
                tab: 1,
                at: 0,
                text: "later".into(),
            },
            AgentCommand::Mode {
                tab: 1,
                mode: "yolo".into(),
            },
            AgentCommand::Restart {
                tab: 1,
                options: Options {
                    model: Some("sonnet".into()),
                    effort: None,
                    mode: Some("plan".into()),
                },
                resume: Some("one".into()),
            },
        ] {
            let sent = encode_action(&action).unwrap();
            assert_eq!(decode_action(&sent), Some(action));
        }
        let conversation = Conversation {
            effort: Some("low".into()),
            queued: vec!["next".into()],
            reclaimed: vec!["back".into()],
            dropped: 7,
            reclaims: 2,
            rewinds: 3,
            checkpoints: vec![(0, "before".into())],
            prompted: None,
            stopping: false,
            since: 7,
            compacting: true,
            subagents: vec![Subagent {
                id: "a".into(),
                title: "look".into(),
                doing: "read".into(),
                since: 2,
                command: true,
            }],
            session: Some("one".into()),
            commands: vec![Slash {
                name: "review".into(),
                about: "r".into(),
            }],
            models: vec![Model {
                id: "sonnet".into(),
                name: "Sonnet".into(),
                efforts: vec!["low".into()],
            }],
            usage: Some(Usage {
                context: 1,
                window: 2,
                cost: 3,
                five_hour: Some(4),
                weekly: None,
                five_hour_resets: 8,
                weekly_resets: 9,
                last: Tokens {
                    input: Some(1),
                    output: Some(2),
                    ..Tokens::default()
                },
                session: Tokens {
                    cache_read: Some(3),
                    reasoning: Some(4),
                    ..Tokens::default()
                },
                limit: 10,
            }),
            breakdown: Some(Breakdown::new(100, [(Part::Skills, 5), (Part::Free, 95)])),
            options: Options {
                effort: Some("low".into()),
                ..Options::default()
            },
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
                    since: 3,
                    took: Some(4),
                },
                Entry::Notice("n".into()),
                Entry::Compacted {
                    before: 2,
                    after: 1,
                },
            ],
            asks: vec![Ask {
                id: 3,
                title: "write".into(),
                choices: vec![Choice {
                    id: "no".into(),
                    name: "Reject".into(),
                    allows: false,
                    lasting: false,
                }],
                questions: vec![Question {
                    text: "q".into(),
                    options: vec![("a".into(), "b".into())],
                    many: true,
                }],
            }],
        };
        let mut sent = encode_conversation(4, &conversation);
        sent.as_object_mut().unwrap().remove("dropped");
        assert_eq!(decode_conversation(&sent).unwrap().dropped, 0);
        let sent = encode_conversation(4, &conversation);
        assert_eq!(decode_conversation(&sent), Some(conversation));
    }
}
