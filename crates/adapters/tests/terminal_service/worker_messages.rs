//! Submitting messages between agents.

use super::*;

/// A worker whose agent keeps what it reads in `got` and writes each `out.N` of its folder.
const LISTENING_WORKER: &str = "stty raw -echo\nprintf '\\033[?2004h'\n\
     exec 3<&0\ncat <&3 >got &\ni=1\nwhile :; do\n\
     if [ -e out.$i ]; then cat out.$i; i=$((i+1)); fi\nsleep 0.02\ndone";

#[test]
fn a_message_to_its_own_worker_is_submitted_once_that_one_can_take_it() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", LISTENING_WORKER);
    let boss = it.boss.clone();
    let send = |text: &str| agents::tell(&boss, 2, text).unwrap();
    it.seen.says(&it.host, 2, Agent::ClaudeCode, None);
    let sent = |text: &str| pasted(1, Agent::Antigravity.name(), &work, text) + "\r";
    let empty = empty(Agent::ClaudeCode);

    it.worker_writes(&empty);
    it.worker_says("working", Activity::Working);
    assert_eq!(send("one"), agents::Told::Held);
    it.worker_holds("");
    // Enter could accept what it asks.
    it.worker_says("blocked", Activity::AwaitingReply);
    it.worker_holds("");
    // Text it was left with.
    it.worker_writes(&screen(Agent::ClaudeCode, &["draft"], 7));
    it.worker_says("done", Activity::Done);
    it.worker_holds("");
    it.worker_writes(&empty);
    let mut expected = sent("one");
    it.worker_holds(&expected);

    // With nothing in the way it leaves at once; a last `\` would turn Enter into a new line.
    it.worker_says("working", Activity::Working);
    it.worker_says("done", Activity::Done);
    std::thread::sleep(Duration::from_millis(1500));
    let told = send(r"two\");
    assert_eq!(told, agents::Told::Submitted);
    expected += &sent("two\\ ");
    it.worker_holds(&expected);
}

#[test]
fn a_message_between_any_agents_is_submitted() {
    let mut sandbox = Sandbox::new();
    let work = sandbox.work();
    let mut it = Orchestrator::with_worker(&mut sandbox, "", LISTENING_WORKER);
    it.seen.says(&it.host, 2, Agent::ClaudeCode, None);
    it.worker_writes(&empty(Agent::ClaudeCode));
    it.worker_says("done", Activity::Done);
    it.says("working", Activity::Working);

    // From a worker to who spawned it, once that one can take it.
    let told = agents::tell(&it.worker, 1, "up").unwrap();
    assert_eq!(told, agents::Told::Held);
    it.holds("");
    it.says("done", Activity::Done);
    // Pr00fview's own line goes first: the worker ended its turn without a report.
    let notice = silent(&it.folder, 1);
    it.holds(&notice);
    it.says("working", Activity::Working);
    it.says("done", Activity::Done);
    it.holds(&(notice + &pasted(2, "Claude Code", &it.folder, "up") + "\r"));

    // From a terminal that did not spawn it.
    open(&it.host, &mut it.seen, 3, &work);
    let mut other = it.boss.clone();
    let me = it.boss[std::ffi::OsStr::new(TERMINAL_VARIABLE)].clone();
    let list = me.to_str().unwrap().split_once(':').unwrap().1;
    other.insert(TERMINAL_VARIABLE.into(), format!("3:{list}").into());
    // What could end the paste or act as a key is taken out.
    agents::tell(&other, 2, "across\nit\x1b[201~\r\x03").unwrap();
    it.worker_holds(&(pasted(3, "a program", &work, "across\nit[201~") + "\r"));
}
