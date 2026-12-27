use super::*;
use agent_client_protocol::{Channel, TransportFrame};
use smol::stream::StreamExt;

struct Agent {
    wire: Channel,
    orders: smol::channel::Sender<Order>,
    events: smol::channel::Receiver<Happened>,
}

impl Agent {
    fn send(&self, mut value: Value) {
        value["jsonrpc"] = json!("2.0");
        let message = serde_json::from_value(value).unwrap();
        self.wire
            .tx
            .unbounded_send(TransportFrame::Single(message))
            .unwrap();
    }

    async fn read(&mut self) -> Value {
        let Some(TransportFrame::Single(message)) = self.wire.rx.next().await else {
            panic!("expected an ACP message");
        };
        serde_json::to_value(message).unwrap()
    }

    async fn request(&mut self, method: &str) -> Value {
        let request = self.read().await;
        assert_eq!(request["method"], method);
        request
    }

    fn order(&self, order: Order) {
        self.orders.try_send(order).unwrap();
    }

    async fn expect(&self, event: Happened) {
        assert_eq!(self.events.recv().await.unwrap(), event);
    }

    async fn prompt(&mut self) -> Value {
        self.order(Order::Prompt("first".into()));
        self.request("session/prompt").await["id"].clone()
    }

    async fn steer(&mut self) -> Value {
        self.order(Order::Steer("more".into()));
        let request = self.request("_session/steering").await;
        assert_eq!(
            request["params"],
            json!({
                "sessionId":"s", "prompt":[{"type":"text","text":"more"}],
                "_meta":{"steering":{"idleBehavior":"promptRequired"}}
            })
        );
        request["id"].clone()
    }
}

fn check(supported: Value, run: impl AsyncFnOnce(Agent)) {
    let (client, wire) = Channel::duplex();
    let (orders, received) = smol::channel::unbounded();
    let (sent, events) = smol::channel::unbounded();
    let agent = async {
        let mut agent = Agent {
            wire,
            orders,
            events,
        };
        let init = agent.request("initialize").await;
        agent.send(json!({"id":init["id"],"result":{
            "protocolVersion":1, "agentCapabilities":{},
            "_meta":{"steering":{"supported":supported}}
        }}));
        let new = agent.request("session/new").await;
        agent.send(json!({"id":new["id"],"result":{"sessionId":"s"}}));
        if supported == true {
            agent.expect(Happened::Steering).await;
        }
        agent.expect(Happened::Ready).await;
        run(agent).await;
    };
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
fn steering_needs_explicit_support_and_a_running_turn() {
    for supported in [json!(false), json!("true"), Value::Null] {
        check(supported, async |mut agent| {
            let prompt = agent.prompt().await;
            agent.order(Order::Steer("more".into()));
            agent.order(Order::Cancel);
            agent.request("session/cancel").await;
            agent.send(json!({"id":prompt,"result":{"stopReason":"end_turn"}}));
            agent.expect(Happened::Steered(false)).await;
            agent.expect(Happened::Stopped { why: None }).await;
        });
    }
    check(json!(true), async |mut agent| {
        agent.order(Order::Steer("too early".into()));
        let prompt = agent.prompt().await;
        agent.expect(Happened::Steered(false)).await;
        agent.send(json!({"id":prompt,"result":{"stopReason":"end_turn"}}));
        agent.expect(Happened::Stopped { why: None }).await;
        agent.order(Order::Steer("too late".into()));
        agent.expect(Happened::Steered(false)).await;
    });
}

#[test]
fn only_consumed_steers_are_acknowledged_as_delivered() {
    check(json!(true), async |mut agent| {
        let prompt = agent.prompt().await;
        for (result, accepted) in [
            (json!({"outcome":"injected"}), true),
            (json!({"outcome":"startedNewTurn"}), true),
            (
                json!({"outcome":"promptRequired","reason":"noRunningTurn"}),
                false,
            ),
            (json!({"outcome":"failed"}), false),
            (json!({"outcome":"unknown"}), false),
            (json!({}), false),
        ] {
            let steer = agent.steer().await;
            agent.send(json!({"id":steer,"result":result}));
            agent.expect(Happened::Steered(accepted)).await;
        }
        let steer = agent.steer().await;
        agent.send(json!({"id":steer,"error":{"code":-32601,"message":"unsupported"}}));
        agent.expect(Happened::Steered(false)).await;
        agent.send(json!({"id":prompt,"result":{"stopReason":"end_turn"}}));
        agent.expect(Happened::Stopped { why: None }).await;
        agent.order(Order::Cancel);
        agent.request("session/cancel").await;
    });
}

#[test]
fn permissions_and_cancel_stay_live_and_the_stop_does_not_wait_for_the_ack() {
    check(json!(true), async |mut agent| {
        let prompt = agent.prompt().await;
        let steer = agent.steer().await;
        agent.send(
            json!({"id":100,"method":"session/request_permission","params":{
                "sessionId":"s","toolCall":{"toolCallId":"t","title":"Read"},
                "options":[{"optionId":"once","name":"Allow","kind":"allow_once"}]
            }}),
        );
        let Happened::Asked(ask) = agent.events.recv().await.unwrap() else {
            panic!("expected a permission request");
        };
        agent.order(Order::Answer(ask.id, "once".into()));
        let answer = agent.read().await;
        assert_eq!(answer["id"], 100);
        assert_eq!(answer["result"]["outcome"]["optionId"], "once");
        agent.order(Order::Tune(Some("missing".into()), None));
        agent.order(Order::Cancel);
        agent.request("session/cancel").await;
        agent.send(json!({"id":prompt,"result":{"stopReason":"cancelled"}}));
        agent
            .expect(Happened::Stopped {
                why: Some("Stopped".into()),
            })
            .await;
        assert!(matches!(
            agent.events.recv().await.unwrap(),
            Happened::Refused { model: true, .. }
        ));
        agent.send(json!({"id":steer,"result":{"outcome":"injected"}}));
        agent.expect(Happened::Steered(true)).await;
        agent.prompt().await;
    });
}
