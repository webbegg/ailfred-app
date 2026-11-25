//! Routines: instructions pi runs on its own on a schedule, read-only, each run in a pi of its
//! own (`run`), its result saved as a conversation. The built-in one is the morning brief. What
//! they are and how they're kept ([`Routines`], a small versioned JSON whose unknown fields
//! survive), when they run ([`schedule`]) and what a run may spend ([`budget`]). No I/O here
//! but `run`'s process. See `docs/routines.md`.

use serde_json::{Map, Value, json};

pub mod budget;
pub mod run;
pub mod schedule;
#[cfg(test)]
mod tests;

pub use schedule::{Day, Schedule, Weekdays, Zone};

/// The file format's version.
pub const VERSION: u64 = 1;
/// The built-in routine's id.
pub const BRIEF_ID: &str = "morning-brief";
/// What a run may spend, input, output and cache together, until changed.
pub const DEFAULT_BUDGET: u64 = 200_000;
/// The model a routine runs on when it names none: a cheap one, on pi's default provider.
pub const CHEAP_MODEL: &str = "claude-haiku-5-5";
/// The morning brief's instructions, until the user changes them.
pub const MORNING_BRIEF: &str = include_str!("routine/morning_brief.md");
/// How many routines there can be, the brief included (Settings lists them all).
pub const MAX: usize = 3;
/// Where the file keeps the number the next routine's id takes, so a deleted one's never comes back.
const NEXT_ID: &str = "next_id";

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    /// Stopped once it spent more tokens than its budget.
    OverBudget,
    /// Stopped once it ran longer than a run may.
    TimedOut,
    /// It couldn't run, or broke off: the reason says why.
    Failed,
}

impl Outcome {
    const NAMES: [(Outcome, &'static str, &'static str); 4] =
        [(Outcome::Ok, "ok", "done"), (Outcome::OverBudget, "over_budget", "over budget"), (Outcome::TimedOut, "timed_out", "timed out"), (Outcome::Failed, "failed", "failed")];

    /// Its name in files.
    pub fn as_str(self) -> &'static str {
        Outcome::NAMES.iter().find(|(o, ..)| *o == self).map_or("failed", |(_, name, _)| name)
    }

    pub fn parse(name: &str) -> Option<Outcome> {
        Outcome::NAMES.iter().find(|(_, n, _)| *n == name).map(|(o, ..)| *o)
    }

    /// In words: "done", "over budget", "timed out", "failed".
    pub fn label(self) -> &'static str {
        Outcome::NAMES.iter().find(|(o, ..)| *o == self).map_or("failed", |(.., label)| label)
    }
}

/// A routine's last run.
#[derive(Clone, Debug, PartialEq)]
pub struct LastRun {
    /// When it started (Unix seconds).
    pub at: i64,
    pub outcome: Outcome,
    /// Why it didn't end well; empty when it did.
    pub reason: String,
    /// What it spent (total tokens).
    pub tokens: u64,
    /// The conversation its result was saved as.
    pub conversation: Option<String>,
    /// It failed for a passing reason (`run::transient`): its slot may be tried again.
    pub transient: bool,
}

/// One routine.
#[derive(Clone, Debug, PartialEq)]
pub struct Routine {
    pub id: String,
    pub name: String,
    /// What pi is told to do.
    pub instructions: String,
    pub schedule: Schedule,
    /// `provider/id` or a model id on pi's default provider; empty: [`CHEAP_MODEL`].
    pub model: String,
    /// It runs on its schedule (Run now runs it either way).
    pub on: bool,
    /// The total tokens a run may spend.
    pub budget: u64,
    /// Ailfred's own (the morning brief): it can't be deleted.
    pub builtin: bool,
    /// The day of the last slot run: a slot runs once, or tried again after a passing failure.
    pub last_slot: Option<Day>,
    /// How many times that slot was tried.
    pub tries: u32,
    pub last: Option<LastRun>,
    /// What this build doesn't know of it, written back as it was.
    extra: Map<String, Value>,
    /// The same of its last run (when it started, then what wasn't known of it): kept while
    /// that's still the last run.
    last_extra: Option<(i64, Map<String, Value>)>,
}

impl Routine {
    /// The built-in brief: weekdays at 08:30, off until the user turns it on.
    pub fn morning_brief() -> Routine {
        Routine {
            name: "Morning brief".into(),
            instructions: MORNING_BRIEF.into(),
            schedule: Schedule { minute: 8 * 60 + 30, days: Weekdays::WEEKDAYS },
            builtin: true,
            ..Routine::custom(BRIEF_ID)
        }
    }

    /// A new routine of the user's, `id`: off, weekdays at 09:00, no instructions yet.
    pub fn custom(id: &str) -> Routine {
        Routine {
            id: id.to_owned(),
            name: "Routine".into(),
            instructions: String::new(),
            schedule: Schedule { minute: 9 * 60, days: Weekdays::WEEKDAYS },
            model: String::new(),
            on: false,
            budget: DEFAULT_BUDGET,
            builtin: false,
            last_slot: None,
            tries: 0,
            last: None,
            extra: Map::new(),
            last_extra: None,
        }
    }

    /// The model to run on: its own, else [`CHEAP_MODEL`].
    pub fn model_or_cheap(&self) -> &str {
        match self.model.trim() {
            "" => CHEAP_MODEL,
            model => model,
        }
    }

    /// The slot due at `now`, if it's on and one is ([`Schedule::due`]), or one to try again
    /// after its run failed for a passing reason ([`Schedule::retry`]).
    pub fn due(&self, zone: &dyn Zone, now: i64) -> Option<(Day, i64)> {
        if !self.on {
            return None;
        }
        let failed = self.last.as_ref().filter(|l| l.outcome == Outcome::Failed && l.transient).map(|l| l.at);
        self.schedule.due(zone, now, self.last_slot, self.last.as_ref().map(|l| l.at)).or_else(|| self.schedule.retry(zone, now, self.last_slot, self.tries, failed))
    }

    /// Slot `day` is taken, before its run starts: it isn't started again, but for a retry.
    pub fn take_slot(&mut self, day: Day) {
        self.tries = if self.last_slot == Some(day) { self.tries.saturating_add(1) } else { 1 };
        self.last_slot = Some(day);
    }

    /// When it runs next, if it's on ([`Schedule::next`]).
    pub fn next(&self, zone: &dyn Zone, now: i64) -> Option<i64> {
        if self.due(zone, now).is_some() {
            return Some(now);
        }
        self.on.then(|| self.schedule.next(zone, now, self.last_slot, self.last.as_ref().map(|l| l.at))).flatten()
    }

    /// From its file's object; None without an id. Each field with the wrong shape falls back.
    fn from_json(value: &Value) -> Option<Routine> {
        let Value::Object(fields) = value else { return None };
        let id = fields.get("id").and_then(Value::as_str).filter(|id| !id.trim().is_empty())?;
        let mut routine = if id == BRIEF_ID { Routine::morning_brief() } else { Routine::custom(id) };
        let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_owned);
        if let Some(name) = text("name").filter(|n| !n.trim().is_empty()) {
            routine.name = name;
        }
        if let Some(instructions) = text("instructions") {
            routine.instructions = instructions;
        }
        if let Some(minute) = text("time").as_deref().and_then(Schedule::parse_time) {
            routine.schedule.minute = minute;
        }
        if let Some(Value::Array(days)) = fields.get("days") {
            routine.schedule.days = Weekdays::from_names(days.iter().filter_map(Value::as_str));
        }
        if let Some(model) = text("model") {
            routine.model = model;
        }
        if let Some(on) = fields.get("on").and_then(Value::as_bool) {
            routine.on = on;
        }
        if let Some(budget) = fields.get("budget").and_then(Value::as_u64).filter(|b| *b > 0) {
            routine.budget = budget;
        }
        routine.last_slot = text("last_slot").as_deref().and_then(Day::parse);
        routine.tries = fields.get("tries").and_then(Value::as_u64).map_or(0, |n| n.min(u64::from(u32::MAX)) as u32);
        routine.last = fields.get("last_run").and_then(last_run);
        routine.extra = fields.iter().filter(|(k, _)| !KNOWN.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        // Kept as it was, should a newer build have more of it.
        if let (Some(Value::Object(last)), Some(run)) = (fields.get("last_run"), &routine.last) {
            let unknown: Map<String, Value> = last.iter().filter(|(k, _)| !LAST_RUN_KNOWN.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            routine.last_extra = (!unknown.is_empty()).then_some((run.at, unknown));
        }
        Some(routine)
    }

    fn to_json(&self) -> Value {
        let mut out = self.extra.clone();
        out.insert("id".into(), json!(self.id));
        out.insert("name".into(), json!(self.name));
        out.insert("builtin".into(), json!(self.builtin));
        out.insert("on".into(), json!(self.on));
        out.insert("time".into(), json!(self.schedule.time()));
        out.insert("days".into(), json!(self.schedule.days.names()));
        out.insert("model".into(), json!(self.model));
        out.insert("budget".into(), json!(self.budget));
        out.insert("instructions".into(), json!(self.instructions));
        if let Some(day) = self.last_slot {
            out.insert("last_slot".into(), json!(day.to_string()));
            out.insert("tries".into(), json!(self.tries));
        }
        if let Some(run) = &self.last {
            // What a newer build kept in it stays, unless this is another run.
            let mut fields = match &self.last_extra {
                Some((at, fields)) if *at == run.at => fields.clone(),
                _ => Map::new(),
            };
            fields.insert("at".into(), json!(run.at));
            fields.insert("outcome".into(), json!(run.outcome.as_str()));
            fields.insert("reason".into(), json!(run.reason));
            fields.insert("tokens".into(), json!(run.tokens));
            fields.insert("transient".into(), json!(run.transient));
            match &run.conversation {
                Some(id) => fields.insert("conversation".into(), json!(id)),
                None => fields.remove("conversation"),
            };
            out.insert("last_run".into(), Value::Object(fields));
        }
        Value::Object(out)
    }
}

/// A routine's fields this build reads; the rest are kept as they were.
const KNOWN: [&str; 12] = ["id", "name", "builtin", "on", "time", "days", "model", "budget", "instructions", "last_slot", "tries", "last_run"];
/// A last run's fields this build reads.
const LAST_RUN_KNOWN: [&str; 6] = ["at", "outcome", "reason", "tokens", "conversation", "transient"];

/// A last run from its file's object; None if its time or outcome can't be read.
fn last_run(value: &Value) -> Option<LastRun> {
    Some(LastRun {
        at: value.get("at")?.as_i64()?,
        outcome: Outcome::parse(value.get("outcome")?.as_str()?)?,
        reason: value.get("reason").and_then(Value::as_str).unwrap_or_default().to_owned(),
        tokens: value.get("tokens").and_then(Value::as_u64).unwrap_or(0),
        conversation: value.get("conversation").and_then(Value::as_str).map(str::to_owned),
        transient: value.get("transient").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The routines, as kept in their file.
#[derive(Clone, Debug, PartialEq)]
pub struct Routines {
    pub list: Vec<Routine>,
    version: u64,
    extra: Map<String, Value>,
}

impl Default for Routines {
    fn default() -> Self {
        Routines::seeded()
    }
}

impl Routines {
    /// What there is before any file: the brief, off.
    pub fn seeded() -> Routines {
        Routines { list: vec![Routine::morning_brief()], version: VERSION, extra: Map::new() }
    }

    /// The routines a file holds; None if it isn't a JSON object. A field with the wrong shape
    /// falls back to its default, a routine without an id is left out, and the brief is there
    /// whatever the file says.
    pub fn parse(text: &str) -> Option<Routines> {
        let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(text) else { return None };
        let version = fields.remove("version").and_then(|v| v.as_u64()).unwrap_or(VERSION).max(VERSION);
        let mut list: Vec<Routine> = match fields.remove("routines") {
            Some(Value::Array(items)) => items.iter().filter_map(Routine::from_json).collect(),
            _ => Vec::new(),
        };
        let mut seen = std::collections::HashSet::new();
        list.retain(|r| seen.insert(r.id.clone()));
        if !list.iter().any(|r| r.id == BRIEF_ID) {
            list.insert(0, Routine::morning_brief());
        }
        Some(Routines { list, version, extra: fields })
    }

    /// As a file: what this build knows, and what it doesn't as it was.
    pub fn to_json(&self) -> String {
        let mut out = self.extra.clone();
        out.insert("version".into(), json!(self.version));
        out.insert("routines".into(), Value::Array(self.list.iter().map(Routine::to_json).collect()));
        serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<&Routine> {
        self.list.iter().find(|r| r.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Routine> {
        self.list.iter_mut().find(|r| r.id == id)
    }

    /// A new routine of the user's ([`Routine::custom`]): its id, or None with [`MAX`] already.
    pub fn add(&mut self) -> Option<String> {
        if self.list.len() >= MAX {
            return None;
        }
        let taken = self.list.iter().filter_map(|r| r.id.strip_prefix("routine-")?.parse::<u64>().ok()).max().unwrap_or(0);
        let kept = self.extra.get(NEXT_ID).and_then(Value::as_u64).unwrap_or(1);
        let n = kept.max(taken + 1);
        self.extra.insert(NEXT_ID.into(), json!(n + 1));
        let id = format!("routine-{n}");
        self.list.push(Routine::custom(&id));
        Some(id)
    }

    /// Deletes routine `id`, unless it's built in. Whether it did.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|r| r.builtin || r.id != id);
        self.list.len() != before
    }
}
