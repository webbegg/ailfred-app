//! One routine run: a pi of its own in RPC mode (the chat's is never involved), told the
//! routine's instructions once it has shown that Ailfred's guard loaded (its `get_commands`
//! lists the guard's command from the guard's file, as the chat's pi is checked); without that,
//! the run fails and pi is never prompted. Nobody is there to answer: every dialog pi opens is
//! declined, so the guard blocks what it would have asked about (and, read-only, it asks about
//! nothing). It's stopped once it spends more than its budget, writes more than its output cap
//! or runs past its time: pi's `abort` first, then SIGTERM to its process group (its MCP
//! servers too), SIGKILL after a grace. [`Protocol`] holds the protocol without I/O; [`Run`]
//! drives it against the process, and stops it when dropped or told to ([`Stopper`]).

use std::io::{Read, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Outcome;
use super::budget::Tokens;
use crate::pi::{Core, Requirement};
use crate::reply::Event;

/// The `get_commands` command's id: pi's response names it.
const COMMANDS_ID: &str = "routine-commands";
/// The `abort` command's id.
const ABORT_ID: &str = "routine-abort";
/// What a run that couldn't confirm the guard says.
pub const NO_GUARD: &str = "Ailfred's guard didn't load in pi, so the routine didn't run.";
/// What a run stopped by Ailfred quitting (or its [`Run`] dropped) says.
pub const QUIT: &str = "Ailfred quit before the routine finished.";
/// How much of the model's text a run may write, its thinking and tool calls' arguments too.
pub const OUTPUT_CAP: u64 = 1 << 20;
/// How long pi may take to answer whether the guard loaded.
pub const GUARD_TIME: Duration = Duration::from_secs(120);
/// The grace of a run stopped from outside ([`Stopper`], a dropped [`Run`]): for its abort, and
/// again after SIGTERM, so quitting waits well under a second.
pub const QUIT_GRACE: Duration = Duration::from_millis(300);
/// How long a stopped pi gets to answer its `abort`, at most, before SIGTERM.
const ABORT_WAIT: Duration = Duration::from_millis(500);

/// What a run may take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Total tokens.
    pub budget: u64,
    /// Bytes of the model's text ([`OUTPUT_CAP`]).
    pub output: u64,
    /// Wall-clock time.
    pub time: Duration,
    /// How long pi may take to say whether the guard loaded ([`GUARD_TIME`]).
    pub guard: Duration,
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
    /// It failed for a passing reason ([`transient`]): pi didn't start or didn't answer in time,
    /// or the network failed. The schedule may try its slot again.
    pub transient: bool,
}

/// The protocol of one run, without I/O: each call returns the commands to write to pi.
pub struct Protocol {
    core: Core,
    requirement: Requirement,
    prompt: String,
    budget: u64,
    /// The bytes of the model's text it may write, and those it wrote.
    output: u64,
    written: u64,
    /// Waiting for pi's commands, before anything else goes to it.
    asking: bool,
    tokens: Tokens,
    events: Arc<Mutex<Vec<Event>>>,
    ended: Option<(Outcome, String)>,
    /// It failed for a passing reason its text doesn't tell ([`transient`]).
    passing: bool,
}

impl Protocol {
    /// A run of `prompt` that must find `requirement` (the guard's command) first and may spend
    /// `budget` tokens.
    pub fn new(requirement: Requirement, prompt: &str, budget: u64) -> Protocol {
        Protocol {
            core: Core::default(),
            requirement,
            prompt: prompt.to_owned(),
            budget,
            output: OUTPUT_CAP,
            written: 0,
            asking: false,
            tokens: Tokens::default(),
            events: Arc::default(),
            ended: None,
            passing: false,
        }
    }

    /// The same, writing `bytes` of the model's text at most.
    pub fn capped(self, bytes: u64) -> Protocol {
        Protocol { output: bytes, ..self }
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
        if record["type"] == "message_update" {
            let delta = record["assistantMessageEvent"]["delta"].as_str().map_or(0, str::len);
            self.written = self.written.saturating_add(delta as u64);
        }
        let commands = self.core.record(record);
        let last = self.events.lock().unwrap_or_else(|e| e.into_inner()).last().cloned();
        match last {
            Some(Event::Done) => self.end(Outcome::Ok, String::new()),
            Some(Event::Fail(why) | Event::Lost(why)) => self.end(Outcome::Failed, why),
            _ if self.tokens.total() > self.budget => {
                let reason = format!("It spent {} tokens, over its budget of {}, and was stopped.", self.tokens.total(), self.budget);
                self.end(Outcome::OverBudget, reason);
            }
            _ if self.written > self.output => {
                let reason = format!("It wrote more than {} KiB, over what a run may write, and was stopped.", self.output / 1024);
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

    /// pi's process ended (or its output closed): before it answered whether the guard loaded,
    /// it didn't start, which may pass.
    pub fn exited(&mut self) {
        let reason = if self.asking { "pi ended before it said whether Ailfred's guard loaded." } else { "pi ended before the routine finished." };
        if self.ended.is_none() && self.asking {
            self.passing = true;
        }
        self.end(Outcome::Failed, reason.to_owned());
    }

    /// Whether it's still waiting for pi to say whether the guard loaded.
    pub fn asking(&self) -> bool {
        self.asking && self.ended.is_none()
    }

    /// pi didn't say within `time` whether the guard loaded: it isn't prompted, and a later try
    /// may go well.
    pub fn guard_late(&mut self, time: Duration) {
        if self.ended.is_none() {
            self.passing = true;
        }
        self.end(Outcome::Failed, format!("pi didn't say within {} s whether Ailfred's guard loaded, so the routine didn't run.", time.as_secs()));
    }

    pub fn tokens(&self) -> u64 {
        self.tokens.total()
    }

    /// The run's end.
    pub fn finish(self) -> Finished {
        let (outcome, reason) = self.ended.unwrap_or((Outcome::Failed, "The routine didn't finish.".to_owned()));
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        let transient = outcome == Outcome::Failed && (self.passing || transient(&reason));
        Finished { outcome, reason, tokens: self.tokens.total(), events, transient }
    }
}

/// Runs `command` (pi with `--mode rpc` and the routine's settings), the routine's `prompt`
/// going to it once `requirement` is confirmed, within `limits`. Blocks until it's over, pi
/// gone and reaped ([`Run::start`], then [`Run::wait`]).
pub fn run(command: &Command, requirement: Requirement, prompt: &str, limits: Limits) -> Finished {
    match Run::start(command, requirement, prompt, limits) {
        Ok(run) => run.wait(),
        Err(finished) => finished,
    }
}

/// What reaches a run's loop: pi's records, its output closing, a stop from outside.
enum Message {
    Record(Value),
    Closed,
    Stop,
}

/// What a run shares with its [`Stopper`]s.
struct Control {
    /// Into the run's loop.
    tx: Sender<Message>,
    /// Told to stop from outside: the graces shrink to [`QUIT_GRACE`].
    stopping: AtomicBool,
    /// pi is gone and reaped.
    over: Mutex<bool>,
    changed: Condvar,
}

impl Control {
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn set_over(&self) {
        *self.over.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }
}

/// Stops a [`Run`] from another thread (Ailfred quitting).
#[derive(Clone)]
pub struct Stopper(Arc<Control>);

impl Stopper {
    /// Stops the run (its outcome [`QUIT`]: abort, SIGTERM, SIGKILL, each with [`QUIT_GRACE`]),
    /// then waits at most `wait` until its pi is gone; whether it is.
    pub fn stop(&self, wait: Duration) -> bool {
        self.0.stopping.store(true, Ordering::SeqCst);
        let _ = self.0.tx.send(Message::Stop);
        let over = self.0.over.lock().unwrap_or_else(|e| e.into_inner());
        let (over, _) = self.0.changed.wait_timeout_while(over, wait, |over| !*over).unwrap_or_else(|e| e.into_inner());
        *over
    }
}

/// A routine's pi, started: [`Run::wait`] drives it to its end. Dropped before that (a panic,
/// Ailfred quitting), it's stopped as a [`Stopper`] stops it, so it never goes on unbudgeted.
pub struct Run {
    /// Taken by [`Run::wait`] at the end.
    protocol: Option<Protocol>,
    process: crate::spawn::Process,
    stdin: Option<std::fs::File>,
    records: Receiver<Message>,
    control: Arc<Control>,
    limits: Limits,
    started: Instant,
    /// pi is gone and reaped.
    over: bool,
}

impl Run {
    /// Starts pi (`command`) in a process group of its own and asks whether the guard loaded;
    /// a pi that can't start is the run's end, failed.
    pub fn start(command: &Command, requirement: Requirement, prompt: &str, limits: Limits) -> Result<Run, Finished> {
        let mut protocol = Protocol::new(requirement, prompt, limits.budget).capped(limits.output);
        let spawned = match crate::spawn::spawn_grouped(command) {
            Ok(spawned) => spawned,
            Err(e) => {
                protocol.end(Outcome::Failed, format!("pi couldn't start: {e}"));
                return Err(protocol.finish());
            }
        };
        let crate::spawn::Spawned { process, stdin, stdout, stderr } = spawned;
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                eprintln!("pi (routine): {}", String::from_utf8_lossy(&line));
            }
        });
        let (tx, records) = std::sync::mpsc::channel();
        let reader = tx.clone();
        std::thread::spawn(move || read(stdout, reader));
        let control = Arc::new(Control { tx, stopping: AtomicBool::new(false), over: Mutex::new(false), changed: Condvar::new() });
        let mut stdin = Some(stdin);
        write(&mut stdin, protocol.start());
        Ok(Run { protocol: Some(protocol), process, stdin, records, control, limits, started: Instant::now(), over: false })
    }

    /// What stops it from another thread.
    pub fn stopper(&self) -> Stopper {
        Stopper(self.control.clone())
    }

    #[cfg(test)]
    fn id(&self) -> u32 {
        self.process.id()
    }

    /// Drives it until it's over, pi gone and reaped: settled, failed, over budget or its output
    /// cap, past its time, or stopped ([`Stopper`]).
    pub fn wait(mut self) -> Finished {
        let mut protocol = self.protocol.take().expect("a run is waited for once");
        let deadline = self.started + self.limits.time;
        let guard_deadline = self.started + self.limits.guard;
        while protocol.ended().is_none() {
            let now = Instant::now();
            if now >= deadline {
                protocol.timed_out(self.limits.time);
                break;
            }
            if protocol.asking() && now >= guard_deadline {
                protocol.guard_late(self.limits.guard);
                break;
            }
            let until = if protocol.asking() { deadline.min(guard_deadline) } else { deadline };
            match self.records.recv_timeout(until - now) {
                Ok(Message::Record(record)) => {
                    let commands = protocol.record(&record);
                    write(&mut self.stdin, commands);
                }
                Ok(Message::Closed) | Err(RecvTimeoutError::Disconnected) => protocol.exited(),
                Ok(Message::Stop) => protocol.end(Outcome::Failed, QUIT.to_owned()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        self.close(protocol.ended() == Some(Outcome::Ok));
        protocol.finish()
    }

    /// pi's end: one that settled (`ok`) gets its stdin closed, which asks it to shut down;
    /// one stopped early gets `abort` first, its stdin still open, then SIGTERM. Either way,
    /// SIGTERM after a grace, SIGKILL after another, and what's left of its group SIGKILL once
    /// it's gone (its id kept until then), then it's reaped.
    fn close(&mut self, ok: bool) {
        if ok {
            self.stdin = None;
            if !self.gone(self.grace()) {
                self.halt();
            }
        } else {
            self.abort();
            self.halt();
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
        self.stdin = None;
        self.over = true;
        self.control.set_over();
    }

    /// SIGTERM to its group; SIGKILL after a grace.
    fn halt(&mut self) {
        let _ = self.process.terminate();
        if !self.gone(self.grace()) {
            let _ = self.process.kill();
        }
    }

    /// pi's `abort`, then up to [`ABORT_WAIT`] (or the grace, if shorter) for its answer.
    fn abort(&mut self) {
        write(&mut self.stdin, vec![json!({"type": "abort", "id": ABORT_ID})]);
        if self.stdin.is_none() {
            return;
        }
        let began = Instant::now();
        loop {
            let wait = self.grace().min(ABORT_WAIT);
            let left = (began + wait).saturating_duration_since(Instant::now());
            if left.is_zero() || matches!(self.process.ended(), Ok(true)) {
                return;
            }
            match self.records.recv_timeout(left.min(Duration::from_millis(20))) {
                Ok(Message::Record(record)) if record["type"] == "response" && record["id"] == ABORT_ID => return,
                Ok(Message::Closed) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Message::Record(_) | Message::Stop) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// How long pi gets at each step: the run's grace, [`QUIT_GRACE`] once stopped from outside.
    fn grace(&self) -> Duration {
        if self.control.stopping() { self.limits.grace.min(QUIT_GRACE) } else { self.limits.grace }
    }

    /// Waits up to `wait` (less, once stopped from outside) for pi to end, leaving it unreaped.
    fn gone(&mut self, wait: Duration) -> bool {
        let began = Instant::now();
        loop {
            if !matches!(self.process.ended(), Ok(false)) {
                return true;
            }
            let waited = began.elapsed();
            if waited >= wait || (self.control.stopping() && waited >= QUIT_GRACE) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.over {
            eprintln!("Ailfred: a routine's run was dropped before its end; its pi is stopped");
            self.control.stopping.store(true, Ordering::SeqCst);
            self.close(false);
        }
    }
}

/// Whether a run that failed saying `why` may go well a few minutes later: pi couldn't start,
/// or the network or a connection failed. Not a budget, a clock, a refusal or a sign-in.
pub fn transient(why: &str) -> bool {
    const PASSING: [&str; 14] = [
        "pi couldn't start",
        "connection",
        "network",
        "fetch failed",
        "socket hang up",
        "econnreset",
        "econnrefused",
        "econnaborted",
        "etimedout",
        "enotfound",
        "eai_again",
        "enetunreach",
        "ehostunreach",
        "getaddrinfo",
    ];
    let why = why.to_lowercase();
    PASSING.iter().any(|p| why.contains(p))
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

/// Reads pi's records into `tx` until its stdout closes, then says so.
fn read(stdout: impl Read, tx: Sender<Message>) {
    read_records(stdout, &tx);
    let _ = tx.send(Message::Closed);
}

fn read_records(mut stdout: impl Read, tx: &Sender<Message>) {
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
                    if tx.send(Message::Record(record)).is_err() {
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

    const LIMITS: Limits = Limits { budget: 1000, output: OUTPUT_CAP, time: Duration::from_secs(20), guard: Duration::from_secs(20), grace: Duration::from_millis(500) };

    #[test]
    fn writing_more_than_its_output_cap_ends_the_run_over_budget() {
        let mut p = Protocol::new(guard(), "Brief me.", 1_000_000).capped(10);
        p.start();
        p.record(&commands(true));
        p.record(&text("0123456789"));
        assert_eq!(p.ended(), None, "at the cap");
        p.record(&json!({"type": "message_update", "assistantMessageEvent": {"type": "thinking_delta", "contentIndex": 0, "delta": "!"}}));
        assert_eq!(p.ended(), Some(Outcome::OverBudget), "thinking counts too");
        let done = p.finish();
        assert!(done.reason.contains("wrote more than"), "{}", done.reason);
        assert!(!done.transient);
        assert_eq!(Protocol::new(guard(), "x", 1).output, 1 << 20, "1 MiB unless told");
    }

    /// The lines the fake pi read, as logged.
    fn logged(log: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_run_stopped_early_gets_pis_abort_first_and_sigterm_after() {
        let log = scratch("abort");
        // It reads the prompt, spends too much, then logs what comes and, on SIGTERM, says so.
        let then = format!("read line; echo \"$line\" >> '{l}'; trap 'echo TERM >> {l}; exit 0' TERM; printf '%s\\n' '{}'; read line; echo \"$line\" >> '{l}'; sleep 30 & wait", usage(5000), l = log.display());
        let done = run(&fake(&then, &log), guard(), "Brief me.", LIMITS);
        assert_eq!(done.outcome, Outcome::OverBudget, "{done:?}");
        let lines = logged(&log);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[0].contains("get_commands") && lines[1].contains("Brief me."), "{lines:?}");
        assert_eq!(serde_json::from_str::<Value>(&lines[2]).unwrap(), json!({"type": "abort", "id": ABORT_ID}), "abort, stdin still open");
        assert_eq!(lines[3], "TERM", "then SIGTERM");
    }

    #[test]
    fn dropping_a_running_run_kills_its_pi_and_what_pi_started() {
        let log = scratch("drop");
        let pids = log.with_file_name("pids");
        // Deaf to stdin closing and to SIGTERM, with a child of its own.
        let then = format!("trap '' TERM; sleep 30 & echo $! > '{}'; while :; do sleep 0.05; done", pids.display());
        let run = Run::start(&fake(&then, &log), guard(), "Brief me.", LIMITS).expect("started");
        let pi = run.id();
        let end = Instant::now() + Duration::from_secs(5);
        let child = loop {
            if let Some(pid) = std::fs::read_to_string(&pids).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
                break pid;
            }
            assert!(Instant::now() < end, "the fake pi never started its child");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(crate::spawn::tests::alive(pi) && crate::spawn::tests::alive(child));
        let started = Instant::now();
        drop(run);
        assert!(started.elapsed() < Duration::from_secs(2), "bounded: {:?}", started.elapsed());
        assert!(!crate::spawn::tests::alive(pi), "pi is gone, and reaped");
        assert!(crate::spawn::tests::gone(child), "its child went with it");
    }

    #[test]
    fn a_run_stopped_from_outside_ends_within_a_second() {
        let log = scratch("stop");
        let run = Run::start(&fake("trap '' TERM; read line; while :; do sleep 0.05; done", &log), guard(), "Brief me.", Limits { grace: Duration::from_secs(5), ..LIMITS }).expect("started");
        let stopper = run.stopper();
        let waiting = std::thread::spawn(move || run.wait());
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        assert!(stopper.stop(Duration::from_secs(2)), "pi gone");
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        let done = waiting.join().unwrap();
        assert_eq!((done.outcome, done.reason.as_str(), done.transient), (Outcome::Failed, QUIT, false));
        assert!(stopper.stop(Duration::from_millis(10)), "over already: at once");
    }

    #[test]
    fn a_pi_that_doesnt_start_or_answer_may_be_tried_again_but_not_one_that_failed_for_good() {
        let mut missing = Command::new("/no/such/pi");
        missing.arg("--mode").arg("rpc");
        assert!(run(&missing, guard(), "Brief me.", LIMITS).transient, "pi couldn't start");
        let log = scratch("ends-early");
        let mut quits = Command::new("/bin/sh");
        quits.arg("-c").arg(format!("read line; echo \"$line\" >> '{}'; exit 1", log.display()));
        assert!(run(&quits, guard(), "Brief me.", LIMITS).transient, "pi ended before it answered");
        let log = scratch("silent");
        let mut silent = Command::new("/bin/sh");
        silent.arg("-c").arg(format!("read line; echo \"$line\" >> '{}'; sleep 30 & wait", log.display()));
        let started = Instant::now();
        let done = run(&silent, guard(), "Brief me.", Limits { guard: Duration::from_millis(300), ..LIMITS });
        assert_eq!(done.outcome, Outcome::Failed);
        assert!(done.transient && done.reason.contains("didn't say within"), "{done:?}");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        assert_eq!(logged(&log).len(), 1, "never prompted");

        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(false));
        assert!(!p.finish().transient, "no guard: not a passing failure");
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.record(&json!({"type": "message_end", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "Connection error."}}));
        p.record(&json!({"type": "agent_settled"}));
        assert!(p.finish().transient, "the network");
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.record(&usage(1001));
        assert!(!p.finish().transient, "over budget");
        let mut p = Protocol::new(guard(), "Brief me.", 1000);
        p.start();
        p.record(&commands(true));
        p.timed_out(Duration::from_secs(600));
        assert!(!p.finish().transient, "timed out");
    }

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
