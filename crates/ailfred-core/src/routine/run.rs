//! One routine run: a pi of its own in RPC mode (the chat's is never involved), told the
//! routine's instructions once it has shown that Ailfred's guard loaded (its `get_commands`
//! lists the guard's command from the guard's file, as the chat's pi is checked); without that,
//! the run fails and pi is never prompted. Nobody is there to answer: every dialog pi opens is
//! declined, so the guard blocks what it would have asked about (and, read-only, it asks about
//! nothing). It's stopped (SIGTERM) once it spends more than its budget or runs past its time.
//! [`Protocol`] holds the protocol without I/O; [`run`] drives it against the process.

use std::io::{Read, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::Outcome;
use super::budget::Tokens;
use crate::pi::{Core, Requirement};
use crate::reply::Event;

/// The `get_commands` command's id: pi's response names it.
const COMMANDS_ID: &str = "routine-commands";
/// What a run that couldn't confirm the guard says.
pub const NO_GUARD: &str = "Ailfred's guard didn't load in pi, so the routine didn't run.";

/// What a run may take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Total tokens.
    pub budget: u64,
    /// Wall-clock time.
    pub time: Duration,
    /// How long pi gets to exit once its stdin closes, and again after SIGTERM.
    pub grace: Duration,
}

/// How a run went.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub outcome: Outcome,
    /// Why it didn't end well; empty when it did.
    pub reason: String,
    pub tokens: u64,
    /// The reply's events, as the chat's pi would have sent them (`pi::Core`).
    pub events: Vec<Event>,
}

/// The protocol of one run, without I/O: each call returns the commands to write to pi.
pub struct Protocol {
    core: Core,
    requirement: Requirement,
    prompt: String,
    budget: u64,
    /// Waiting for pi's commands, before anything else goes to it.
    asking: bool,
    tokens: Tokens,
    events: Arc<Mutex<Vec<Event>>>,
    ended: Option<(Outcome, String)>,
}

impl Protocol {
    /// A run of `prompt` that must find `requirement` (the guard's command) first and may spend
    /// `budget` tokens.
    pub fn new(requirement: Requirement, prompt: &str, budget: u64) -> Protocol {
        Protocol { core: Core::default(), requirement, prompt: prompt.to_owned(), budget, asking: false, tokens: Tokens::default(), events: Arc::default(), ended: None }
    }

    /// What goes first: the question whether the guard loaded.
    pub fn start(&mut self) -> Vec<Value> {
        self.asking = true;
        vec![json!({"type": "get_commands", "id": COMMANDS_ID})]
    }

    /// A record from pi.
    pub fn record(&mut self, record: &Value) -> Vec<Value> {
        if self.ended.is_some() {
            return Vec::new();
        }
        if record["type"] == "extension_ui_request" && matches!(record["method"].as_str(), Some("select" | "confirm" | "input" | "editor")) {
            // No one to ask: declined, as when the user dismisses it.
            let Some(id) = record["id"].as_str() else { return Vec::new() };
            eprintln!("Ailfred: a routine's pi asked something; declined (no one is there to answer)");
            return vec![json!({"type": "extension_ui_response", "id": id, "cancelled": true})];
        }
        if self.asking {
            if record["type"] != "response" || record["id"] != COMMANDS_ID {
                return Vec::new();
            }
            self.asking = false;
            if !self.requirement.listed_in(record) {
                eprintln!("Ailfred: a routine's pi has no /{} command from {:?}: it isn't prompted", self.requirement.command, self.requirement.paths);
                self.end(Outcome::Failed, NO_GUARD.to_owned());
                return Vec::new();
            }
            let events = self.events.clone();
            let sink: crate::pi::Sink = Arc::new(move |event| events.lock().unwrap_or_else(|e| e.into_inner()).push(event));
            return self.core.send(crate::pi::Prompt { text: self.prompt.clone(), ..Default::default() }, sink);
        }
        self.tokens.record(record);
        let commands = self.core.record(record);
        let last = self.events.lock().unwrap_or_else(|e| e.into_inner()).last().cloned();
        match last {
            Some(Event::Done) => self.end(Outcome::Ok, String::new()),
            Some(Event::Fail(why) | Event::Lost(why)) => self.end(Outcome::Failed, why),
            _ if self.tokens.total() > self.budget => {
                let reason = format!("It spent {} tokens, over its budget of {}, and was stopped.", self.tokens.total(), self.budget);
                self.end(Outcome::OverBudget, reason);
            }
            _ => {}
        }
        commands
    }

    fn end(&mut self, outcome: Outcome, reason: String) {
        if self.ended.is_none() {
            self.ended = Some((outcome, reason));
        }
    }

    /// How it ended, once it did.
    pub fn ended(&self) -> Option<Outcome> {
        self.ended.as_ref().map(|(outcome, _)| *outcome)
    }

    /// It ran past its time.
    pub fn timed_out(&mut self, time: Duration) {
        let minutes = time.as_secs().div_ceil(60);
        self.end(Outcome::TimedOut, format!("It ran for more than {minutes} min and was stopped."));
    }

    /// pi's process ended (or its output closed).
    pub fn exited(&mut self) {
        let reason = if self.asking { "pi ended before it said whether Ailfred's guard loaded." } else { "pi ended before the routine finished." };
        self.end(Outcome::Failed, reason.to_owned());
    }

    pub fn tokens(&self) -> u64 {
        self.tokens.total()
    }

    /// The run's end.
    pub fn finish(self) -> Finished {
        let (outcome, reason) = self.ended.unwrap_or((Outcome::Failed, "The routine didn't finish.".to_owned()));
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        Finished { outcome, reason, tokens: self.tokens.total(), events }
    }
}

/// Runs `command` (pi with `--mode rpc` and the routine's settings), the routine's `prompt`
/// going to it once `requirement` is confirmed, within `limits`. Blocks until it's over, pi
/// gone and reaped.
pub fn run(command: &Command, requirement: Requirement, prompt: &str, limits: Limits) -> Finished {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Instant;
    let mut protocol = Protocol::new(requirement, prompt, limits.budget);
    let spawned = match crate::spawn::spawn(command) {
        Ok(spawned) => spawned,
        Err(e) => {
            protocol.end(Outcome::Failed, format!("pi couldn't start: {e}"));
            return protocol.finish();
        }
    };
    let crate::spawn::Spawned { mut process, stdin, stdout, stderr } = spawned;
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
            eprintln!("pi (routine): {}", String::from_utf8_lossy(&line));
        }
    });
    let (tx, records) = std::sync::mpsc::channel();
    std::thread::spawn(move || read(stdout, tx));
    let mut stdin = Some(stdin);
    write(&mut stdin, protocol.start());
    let deadline = Instant::now() + limits.time;
    while protocol.ended().is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            protocol.timed_out(limits.time);
            break;
        }
        match records.recv_timeout(left) {
            Ok(record) => {
                let commands = protocol.record(&record);
                write(&mut stdin, commands);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => protocol.exited(),
        }
    }
    // Its stdin closing asks pi to shut down; one stopped early gets SIGTERM at once.
    drop(stdin);
    let gone = |process: &mut crate::spawn::Process, wait: Duration| {
        let end = Instant::now() + wait;
        loop {
            if !matches!(process.try_wait(), Ok(None)) {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let stopped = protocol.ended() != Some(Outcome::Ok);
    if stopped || !gone(&mut process, limits.grace) {
        let _ = process.terminate();
        if !gone(&mut process, limits.grace) {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
    protocol.finish()
}

/// Writes `commands` to pi, one JSON line each; false once its stdin is gone.
fn write(stdin: &mut Option<std::fs::File>, commands: Vec<Value>) {
    let Some(pipe) = stdin.as_mut() else { return };
    let mut bytes = Vec::new();
    for command in commands {
        bytes.extend(command.to_string().into_bytes());
        bytes.push(b'\n');
    }
    if !bytes.is_empty() && pipe.write_all(&bytes).and_then(|()| pipe.flush()).is_err() {
        stdin.take();
    }
}

/// Reads pi's records into `tx` until its stdout closes.
fn read(mut stdout: impl Read, tx: std::sync::mpsc::Sender<Value>) {
    let mut lines = crate::pi::Lines::default();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let n = match stdout.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for line in lines.push(&chunk[..n]) {
            match serde_json::from_str::<Value>(&line) {
                Ok(record) => {
                    if tx.send(record).is_err() {
                        return;
                    }
                }
                Err(_) => eprintln!("Ailfred: a routine's pi wrote a line that isn't JSON ({} bytes)", line.len()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn guard() -> Requirement {
        Requirement { command: "ailfred-connections-guard".into(), paths: vec!["/agent/extensions/ailfred-connections-guard.js".into()], refusal: "no guard".into() }
    }

    fn commands(listed: bool) -> Value {
        let path = if listed { "/agent/extensions/ailfred-connections-guard.js" } else { "/elsewhere/g.js" };
        json!({"type": "response", "id": COMMANDS_ID, "command": "get_commands", "success": true, "data": {"commands": [{"name": "ailfred-connections-guard", "source": "extension", "sourceInfo": {"path": path}}]}})
    }

    fn text(delta: &str) -> Value {
        json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "contentIndex": 0, "delta": delta}})
    }

    fn usage(total: u64) -> Value {
        json!({"type": "message_update", "usage": {"totalTokens": total}, "assistantMessageEvent": {"type": "text_delta", "contentIndex": 0, "delta": "."}})
    }

    #[test]
    fn pi_gets_the_instructions_only_once_it_shows_the_guard_loaded() {
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        let first = p.start();
        assert_eq!(first, [json!({"type": "get_commands", "id": COMMANDS_ID})], "nothing else first");
        assert!(p.record(&text("early")).is_empty(), "nothing goes before pi answers");
        let next = p.record(&commands(true));
        assert_eq!(next.len(), 1);
        assert_eq!((next[0]["type"].as_str(), next[0]["message"].as_str()), (Some("prompt"), Some("Brief me.")));
        assert_eq!(p.ended(), None);
        p.record(&text("Today: "));
        p.record(&text("nothing."));
        p.record(&json!({"type": "message_end", "message": {"role": "assistant", "usage": {"totalTokens": 120}}}));
        p.record(&json!({"type": "agent_settled"}));
        assert_eq!(p.ended(), Some(Outcome::Ok));
        let done = p.finish();
        assert_eq!((done.outcome, done.reason.as_str(), done.tokens), (Outcome::Ok, "", 120));
        assert_eq!(done.events, [Event::Text("Today: ".into()), Event::Text("nothing.".into()), Event::Done]);
    }

    #[test]
    fn without_the_guards_command_from_its_file_the_run_fails_and_pi_is_never_prompted() {
        for answer in [commands(false), json!({"type": "response", "id": COMMANDS_ID, "command": "get_commands", "success": false, "error": "?"})] {
            let mut p = Protocol::new(guard(), "Brief me.", 1000);
            p.start();
            assert!(p.record(&answer).is_empty(), "no prompt");
            assert_eq!(p.ended(), Some(Outcome::Failed));
            assert!(p.record(&text("x")).is_empty());
            assert_eq!(p.finish().reason, NO_GUARD);
        }
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.exited();
        assert_eq!(p.ended(), Some(Outcome::Failed), "pi ended before answering");
    }

    #[test]
    fn every_dialog_pi_opens_is_declined_no_one_is_there_to_answer() {
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        let early = json!({"type": "extension_ui_request", "id": "d0", "method": "select", "title": "?", "options": ["a"]});
        assert_eq!(p.record(&early), [json!({"type": "extension_ui_response", "id": "d0", "cancelled": true})], "before the guard's answer too");
        p.record(&commands(true));
        let confirm = json!({"type": "extension_ui_request", "id": "d1", "method": "confirm", "title": "Ailfred guard: allow?", "message": "GMAIL_SEND_EMAIL"});
        assert_eq!(p.record(&confirm), [json!({"type": "extension_ui_response", "id": "d1", "cancelled": true})]);
        let notify = json!({"type": "extension_ui_request", "id": "n1", "method": "notify", "message": "hi"});
        assert!(p.record(&notify).is_empty(), "nothing to answer");
        assert_eq!(p.ended(), None, "the run goes on, the action blocked");
    }

    #[test]
    fn spending_more_than_the_budget_ends_the_run_over_budget() {
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.record(&usage(900));
        assert_eq!(p.ended(), None);
        p.record(&usage(1001));
        assert_eq!(p.ended(), Some(Outcome::OverBudget));
        let done = p.finish();
        assert_eq!(done.tokens, 1001);
        assert!(done.reason.contains("1001") && done.reason.contains("1000"), "{}", done.reason);
    }

    #[test]
    fn a_failed_reply_fails_the_run_with_its_error_and_running_late_times_it_out() {
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.record(&json!({"type": "message_end", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "overloaded"}}));
        p.record(&json!({"type": "agent_settled"}));
        let done = p.finish();
        assert_eq!((done.outcome, done.reason.as_str()), (Outcome::Failed, "overloaded"));
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.timed_out(Duration::from_secs(600));
        let done = p.finish();
        assert_eq!(done.outcome, Outcome::TimedOut);
        assert!(done.reason.contains("10 min"), "{}", done.reason);
    }

    /// A fake pi: answers `get_commands` (listing the guard), then runs `then` (sh).
    fn fake(then: &str, log: &std::path::Path) -> Command {
        let listed = commands(true).to_string();
        let mut sh = Command::new("/bin/sh");
        sh.arg("-c").arg(format!("read line; echo \"$line\" >> '{}'; printf '%s\\n' '{listed}'; {then}", log.display()));
        sh
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ailfred-routine-run-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("stdin.log")
    }

    const LIMITS: Limits = Limits { budget: 1000, time: Duration::from_secs(20), grace: Duration::from_millis(500) };

    #[test]
    fn a_run_reads_pis_reply_and_ends_when_it_settles() {
        let log = scratch("ok");
        let records = [text("Brief."), json!({"type": "message_end", "message": {"role": "assistant", "usage": {"totalTokens": 42}}}), json!({"type": "agent_settled"})];
        let lines: Vec<String> = records.iter().map(|r| format!("'{r}'")).collect();
        let then = format!("read line; echo \"$line\" >> '{}'; printf '%s\\n' {}; cat > /dev/null", log.display(), lines.join(" "));
        let done = run(&fake(&then, &log), guard(), "Brief me.", LIMITS);
        assert_eq!((done.outcome, done.tokens), (Outcome::Ok, 42), "{done:?}");
        assert_eq!(done.events, [Event::Text("Brief.".into()), Event::Done]);
        let sent = std::fs::read_to_string(&log).unwrap();
        assert!(sent.lines().next().unwrap().contains("get_commands") && sent.lines().nth(1).unwrap().contains("Brief me."), "{sent}");
    }

    #[test]
    fn a_run_over_budget_or_past_its_time_is_stopped_at_once() {
        let log = scratch("over");
        let then = format!("read line; printf '%s\\n' '{}'; sleep 30", usage(5000));
        let started = Instant::now();
        let done = run(&fake(&then, &log), guard(), "Brief me.", LIMITS);
        assert_eq!(done.outcome, Outcome::OverBudget, "{done:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "SIGTERM, not waited for: {:?}", started.elapsed());

        let log = scratch("late");
        let started = Instant::now();
        let done = run(&fake("read line; sleep 30", &log), guard(), "Brief me.", Limits { time: Duration::from_secs(1), ..LIMITS });
        assert_eq!(done.outcome, Outcome::TimedOut, "{done:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn a_pi_that_ends_mid_run_or_cant_start_fails_it() {
        let log = scratch("ends");
        let done = run(&fake("read line; exit 1", &log), guard(), "Brief me.", LIMITS);
        assert_eq!(done.outcome, Outcome::Failed, "{done:?}");
        let mut missing = Command::new("/no/such/pi");
        missing.arg("--mode").arg("rpc");
        let done = run(&missing, guard(), "Brief me.", LIMITS);
        assert_eq!(done.outcome, Outcome::Failed);
        assert!(done.reason.contains("pi couldn't start"), "{}", done.reason);
    }
}
