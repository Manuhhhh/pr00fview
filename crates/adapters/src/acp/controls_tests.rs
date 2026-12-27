use super::*;
use agent_client_protocol::{Channel, TransportFrame};
use smol::stream::StreamExt;

struct Peer {
    wire: Channel,
    orders: smol::channel::Sender<Order>,
    events: smol::channel::Receiver<Happened>,
}

impl Peer {
    fn send(&self, mut value: Value) {
        value["jsonrpc"] = json!("2.0");
        let message = serde_json::from_value(value).unwrap();
        self.wire
            .tx
            .unbounded_send(TransportFrame::Single(message))
            .unwrap();
    }

    async fn request(&mut self, method: &str) -> Value {
        let Some(TransportFrame::Single(message)) = self.wire.rx.next().await else {
            panic!("expected {method}");
        };
        let request = serde_json::to_value(message).unwrap();
        assert_eq!(request["method"], method);
        request
    }

    async fn open(&mut self, result: Value) {
        let init = self.request("initialize").await;
        self.send(json!({"id":init["id"],"result":{"protocolVersion":1,"agentCapabilities":{}}}));
        let new = self.request("session/new").await;
        self.send(json!({"id":new["id"],"result":result}));
    }

    async fn next(&self) -> Happened {
        self.events.recv().await.unwrap()
    }
}

fn check(run: impl AsyncFnOnce(Peer)) {
    let (client, wire) = Channel::duplex();
    let (orders, received) = smol::channel::unbounded();
    let (sent, events) = smol::channel::unbounded();
    let agent = run(Peer {
        wire,
        orders,
        events,
    });
    let session = async {
        let tell = Arc::new(move |event| sent.try_send(event).unwrap());
        let error = talk(client, None, "/workspace".into(), received, tell).await;
        panic!("unexpected end: {error:?}");
    };
    let timeout = async {
        smol::Timer::after(Duration::from_secs(5)).await;
        panic!("ACP exchange timed out");
    };
    smol::block_on(smol::future::or(agent, smol::future::or(session, timeout)));
}

#[test]
fn legacy_models_survive_commands_and_change_before_the_prompt() {
    check(async |mut peer| {
        peer.open(
            json!({"sessionId":"s","models":{"currentModelId":"b","availableModels":[
                {"modelId":"a","name":"Alpha"},{"modelId":"b","name":"Beta"}
            ]}}),
        )
        .await;
        assert!(matches!(peer.next().await, Happened::Catalog {models,..}
            if models[0].id == "b" && models[1].name == "Alpha" && models[0].efforts.is_empty()));
        assert_eq!(peer.next().await, Happened::Ready);
        peer.send(
            json!({"method":"session/update","params":{"sessionId":"s","update":{
                "sessionUpdate":"available_commands_update",
                "availableCommands":[{"name":"review","description":"Review changes"}]
            }}}),
        );
        assert!(
            matches!(peer.next().await, Happened::Catalog {commands,models}
            if commands[0].name == "review" && models[0].id == "b")
        );
        peer.orders
            .try_send(Order::Tune(Some("a".into()), None))
            .unwrap();
        peer.orders.try_send(Order::Prompt("hello".into())).unwrap();
        let set = peer.request("session/set_model").await;
        assert_eq!(set["params"], json!({"sessionId":"s","modelId":"a"}));
        peer.send(json!({"id":set["id"],"result":{}}));
        assert!(
            matches!(peer.next().await, Happened::Catalog {commands,models}
            if commands[0].about == "Review changes" && models[0].id == "a")
        );
        peer.request("session/prompt").await;
    });
}

fn options(model: &str, effort: Option<&str>) -> Value {
    let mut values = vec![
        json!({"id":"agent","category":"mode","type":"select","name":"Agent",
               "currentValue":"build","options":[{"value":"build","name":"Build"}]}),
        json!({"id":"engine","category":"model","type":"select","name":"Model",
        "currentValue":model,"options":[{"group":"p","name":"Provider","options":[
            {"value":"p/a","name":"Alpha"},{"value":"p/b","name":"Beta"}
        ]}]}),
    ];
    if let Some(effort) = effort {
        let level = if model == "p/a" { "low" } else { "max" };
        values.push(
            json!({"id":format!("level-{model}"),"category":"thought_level",
            "type":"select","name":"Thinking","currentValue":effort,
            "options":[{"value":"default","name":"Default"},{"value":level,"name":"More"}]}),
        );
    }
    Value::Array(values)
}

#[test]
fn tune_uses_the_new_models_selector_and_rejects_stale_efforts() {
    check(async |mut peer| {
        peer.open(
            json!({"sessionId":"s","configOptions":options("p/a",Some("low")),
            "models":{"currentModelId":"legacy","availableModels":[{"modelId":"legacy"}]}}),
        )
        .await;
        assert!(matches!(peer.next().await,Happened::Catalog{ models,.. }
            if models.len() == 2 && models[0].id == "p/a" && models[0].efforts == ["default","low"]
                && models[1].efforts.is_empty()));
        assert_eq!(peer.next().await, Happened::Effort(Some("low".into())));
        assert_eq!(peer.next().await, Happened::Ready);
        peer.orders
            .try_send(Order::Tune(Some("p/b".into()), Some("max".into())))
            .unwrap();
        let model = peer.request("session/set_config_option").await;
        assert_eq!(
            model["params"],
            json!({"sessionId":"s","configId":"engine","value":"p/b"})
        );
        peer.send(
            json!({"id":model["id"],"result":{"configOptions":options("p/b",Some("default"))}}),
        );
        assert!(matches!(peer.next().await,Happened::Catalog{ models,.. }
            if models[0].id == "p/b" && models[0].efforts == ["default","max"]
                && models[1].efforts.is_empty()));
        assert_eq!(peer.next().await, Happened::Effort(Some("default".into())));
        let effort = peer.request("session/set_config_option").await;
        assert_eq!(
            effort["params"],
            json!({"sessionId":"s","configId":"level-p/b","value":"max"})
        );
        peer.send(json!({"id":effort["id"],"result":{"configOptions":options("p/b",Some("max"))}}));
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("max".into())));

        peer.orders
            .try_send(Order::Tune(None, Some("low".into())))
            .unwrap();
        assert!(matches!(
            peer.next().await,
            Happened::Refused {
                model: false,
                effort: true,
                ..
            }
        ));
        peer.orders
            .try_send(Order::Tune(Some("p/a".into()), None))
            .unwrap();
        let model = peer.request("session/set_config_option").await;
        peer.send(json!({"id":model["id"],"error":{"code":-32602,"message":"unavailable"}}));
        assert!(
            matches!(peer.next().await,Happened::Refused{model:true,effort:false,why}
            if why.contains("unavailable"))
        );
        peer.orders
            .try_send(Order::Prompt("still here".into()))
            .unwrap();
        peer.request("session/prompt").await;
    });
}

#[test]
fn a_tune_during_a_prompt_waits_for_the_turn_and_does_not_block_cancel() {
    check(async |mut peer| {
        peer.open(json!({"sessionId":"s","configOptions":options("p/a",Some("low"))}))
            .await;
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("low".into())));
        assert_eq!(peer.next().await, Happened::Ready);
        peer.orders.try_send(Order::Prompt("first".into())).unwrap();
        let prompt = peer.request("session/prompt").await;
        peer.orders
            .try_send(Order::Tune(Some("p/b".into()), None))
            .unwrap();
        peer.orders.try_send(Order::Cancel).unwrap();
        peer.request("session/cancel").await;
        peer.send(json!({"id":prompt["id"],"result":{"stopReason":"cancelled"}}));
        assert!(matches!(peer.next().await, Happened::Stopped { .. }));
        peer.orders
            .try_send(Order::Prompt("second".into()))
            .unwrap();
        let model = peer.request("session/set_config_option").await;
        peer.send(json!({"id":model["id"],"result":{"configOptions":options("p/b",None)}}));
        assert!(matches!(peer.next().await,Happened::Catalog{models,..}
            if models[0].id == "p/b" && models[0].efforts.is_empty()));
        assert_eq!(peer.next().await, Happened::Effort(None));
        peer.request("session/prompt").await;
    });
}

#[test]
fn commands_before_new_and_later_config_updates_keep_one_catalog() {
    check(async |mut peer| {
        let init = peer.request("initialize").await;
        peer.send(json!({"id":init["id"],"result":{"protocolVersion":1,"agentCapabilities":{}}}));
        let new = peer.request("session/new").await;
        peer.send(
            json!({"method":"session/update","params":{"sessionId":"s","update":{
                "sessionUpdate":"available_commands_update",
                "availableCommands":[{"name":"help","description":"Help"}]
            }}}),
        );
        peer.send(
            json!({"id":new["id"],"result":{"sessionId":"s","configOptions":options("p/a",None)}}),
        );
        assert!(
            matches!(peer.next().await, Happened::Catalog{commands,models}
            if commands[0].name == "help" && models[0].id == "p/a")
        );
        assert_eq!(peer.next().await, Happened::Ready);
        peer.send(
            json!({"method":"session/update","params":{"sessionId":"s","update":{
                "sessionUpdate":"config_option_update","configOptions":options("p/b", Some("max"))
            }}}),
        );
        assert!(
            matches!(peer.next().await, Happened::Catalog{commands,models}
            if commands[0].name == "help" && models[0].id == "p/b" && models[0].efforts == ["default","max"])
        );
        assert_eq!(peer.next().await, Happened::Effort(Some("max".into())));
        peer.send(
            json!({"method":"session/update","params":{"sessionId":"s","update":{
                "sessionUpdate":"available_commands_update","availableCommands":[]
            }}}),
        );
        assert!(
            matches!(peer.next().await, Happened::Catalog{commands,models}
            if commands.is_empty() && models[0].id == "p/b" && models[0].efforts == ["default","max"])
        );
    });
}

#[test]
fn a_partial_model_change_keeps_a_chosen_effort_when_still_offered() {
    check(async |mut peer| {
        peer.open(json!({"sessionId":"s","configOptions":options("p/a",Some("low"))}))
            .await;
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("low".into())));
        assert_eq!(peer.next().await, Happened::Ready);
        peer.orders
            .try_send(Order::Tune(None, Some("default".into())))
            .unwrap();
        let set = peer.request("session/set_config_option").await;
        assert_eq!(set["params"]["configId"], "level-p/a");
        peer.send(
            json!({"id":set["id"],"result":{"configOptions":options("p/a",Some("default"))}}),
        );
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("default".into())));

        peer.orders
            .try_send(Order::Tune(Some("p/b".into()), None))
            .unwrap();
        peer.orders.try_send(Order::Prompt("go".into())).unwrap();
        let model = peer.request("session/set_config_option").await;
        peer.send(json!({"id":model["id"],"result":{"configOptions":options("p/b",Some("max"))}}));
        let effort = peer.request("session/set_config_option").await;
        assert_eq!(effort["params"]["configId"], "level-p/b");
        assert_eq!(effort["params"]["value"], "default");
        peer.send(
            json!({"id":effort["id"],"result":{"configOptions":options("p/b",Some("default"))}}),
        );
        peer.request("session/prompt").await;
    });
}

#[test]
fn a_success_without_the_requested_effort_is_not_confirmation() {
    check(async |mut peer| {
        peer.open(json!({"sessionId":"s","configOptions":options("p/a",Some("low"))}))
            .await;
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("low".into())));
        assert_eq!(peer.next().await, Happened::Ready);
        peer.orders
            .try_send(Order::Tune(None, Some("default".into())))
            .unwrap();
        let set = peer.request("session/set_config_option").await;
        peer.send(json!({"id":set["id"],"result":{"configOptions":options("p/a",Some("low"))}}));
        assert!(matches!(peer.next().await, Happened::Catalog { .. }));
        assert_eq!(peer.next().await, Happened::Effort(Some("low".into())));
        assert!(matches!(
            peer.next().await,
            Happened::Refused {
                model: false,
                effort: true,
                ..
            }
        ));
        peer.orders
            .try_send(Order::Tune(Some("missing".into()), Some("default".into())))
            .unwrap();
        assert!(matches!(
            peer.next().await,
            Happened::Refused {
                model: true,
                effort: true,
                ..
            }
        ));
        peer.orders.try_send(Order::Prompt("go".into())).unwrap();
        peer.request("session/prompt").await;
    });
}
