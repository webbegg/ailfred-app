//! Routines in the app (`docs/routines.md`): kept in `routines.json` in the app's folder
//! ([`Shared`], written by a thread of its own), started by a timer thread when one is due
//! ([`start_timer`]: it wakes for the next run, each minute, and on the Mac's wake), each run in
//! a pi of its own, read-only ([`execute`]), and what came saved as a conversation of its own
//! ([`delivery`]) with a notification ([`notify`]). What a routine is and when it runs is the
//! core's (`ailfred_core::routine`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ailfred_core::routine::run::{self, Finished, Limits, Stopper};
use ailfred_core::routine::schedule::{self, Local};
use ailfred_core::routine::{Day, Outcome, Routine, Routines, Zone};

use crate::history;

#[cfg(test)]
mod tests;
pub mod wake;

/// The routines' file in the app's folder.
pub const FILE: &str = "routines.json";
/// How long a run may take, wall clock.
pub const TIME_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long a routine's pi gets to exit, then again after SIGTERM.
const GRACE: Duration = Duration::from_secs(5);
/// How long quitting waits for the runs going to stop.
pub const QUIT_WAIT: Duration = Duration::from_secs(1);
/// The longest the timer sleeps.
const TICK: Duration = Duration::from_secs(60);

/// Where this build keeps its routines.
pub fn path_now() -> PathBuf {
    history::app_dir_now().join(FILE)
}

/// The routines in `path`: seeded without a file; one that isn't JSON is moved aside (beside it,
/// `.unreadable`), not overwritten, and they start seeded. One that can't be read (its
/// permissions, the disk) is an error, what Settings says: it's never written over.
fn load(path: &Path) -> Result<Routines, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Routines::seeded()),
        Err(e) => {
            eprintln!("Ailfred: reading {} failed: {e}; it's left as it is and the routines aren't saved", path.display());
            return Err(format!("Your routines ({FILE}) couldn't be read ({e}), so they're left as they are: what you change here isn't saved, until Ailfred can read them again when it next starts."));
        }
    };
    if let Some(routines) = Routines::parse(&text) {
        return Ok(routines);
    }
    let mut aside = path.as_os_str().to_owned();
    aside.push(".unreadable");
    match std::fs::rename(path, &aside) {
        Ok(()) => eprintln!("Ailfred: {} isn't JSON; moved to {} and the routines start as new", path.display(), PathBuf::from(&aside).display()),
        Err(e) => eprintln!("Ailfred: {} isn't JSON and couldn't be moved aside: {e}", path.display()),
    }
    Ok(Routines::seeded())
}

/// The routines, shared by the host, Settings and the timer: changed in memory, then written by
/// a thread of their own.
#[derive(Clone)]
pub struct Shared {
    inner: Arc<Inner>,
}

struct Inner {
    routines: Mutex<Routines>,
    /// The number of the last change, counted under `routines`' lock: its file's thread writes
    /// only a save newer than the last it wrote.
    changes: AtomicU64,
    /// Their file's thread; None in memory only.
    saves: Option<Sender<Save>>,
    /// Why they're in memory only, their file unreadable ([`load`]).
    problem: Option<String>,
    /// When the Mac last woke: catch-up waits for its network ([`schedule::settling`]).
    woke: Mutex<Option<i64>>,
    /// What stops each run going now; Ailfred quitting stops them all.
    runs: Mutex<HashMap<String, Stopper>>,
    quitting: AtomicBool,
    /// Wakes the timer (a change, the Mac's wake).
    poke: Mutex<Option<Sender<()>>>,
    /// The routines running now.
    running: Mutex<HashSet<String>>,
}

enum Save {
    /// The file as of change number .0.
    Text(u64, String),
    Flush(Sender<()>),
}

impl Shared {
    /// The routines in `path`, written back there on each change.
    pub fn open(path: PathBuf) -> Shared {
        let routines = match load(&path) {
            Ok(routines) => routines,
            Err(problem) => return Shared::with(Routines::seeded(), None, Some(problem)),
        };
        let (saves, inbox) = mpsc::channel::<Save>();
        std::thread::spawn(move || {
            let mut written = 0;
            for save in inbox {
                match save {
                    // Sent after the lock is let go, an older change's can come after a newer's.
                    Save::Text(change, _) if change <= written => {}
                    Save::Text(change, text) => {
                        written = change;
                        let written = path.parent().map_or(Ok(()), history::ensure_private_dir).and_then(|()| history::write_atomic(&path, text.as_bytes()));
                        if let Err(e) = written {
                            eprintln!("Ailfred: saving the routines failed: {e}");
                        }
                    }
                    Save::Flush(done) => drop(done.send(())),
                }
            }
        });
        Shared::with(routines, Some(saves), None)
    }

    /// `routines` in memory only (the Settings window's placeholder, tests).
    pub fn memory(routines: Routines) -> Shared {
        Shared::with(routines, None, None)
    }

    fn with(routines: Routines, saves: Option<Sender<Save>>, problem: Option<String>) -> Shared {
        Shared {
            inner: Arc::new(Inner {
                routines: Mutex::new(routines),
                changes: AtomicU64::new(0),
                saves,
                problem,
                woke: Mutex::default(),
                runs: Mutex::default(),
                quitting: AtomicBool::new(false),
                poke: Mutex::default(),
                running: Mutex::default(),
            }),
        }
    }

    /// Why the routines aren't saved: their file couldn't be read.
    pub fn problem(&self) -> Option<String> {
        self.inner.problem.clone()
    }

    pub fn get(&self) -> Routines {
        self.inner.routines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Changes them with `change`, then saves them and wakes the timer.
    pub fn update<R>(&self, change: impl FnOnce(&mut Routines) -> R) -> R {
        let mut routines = self.inner.routines.lock().unwrap_or_else(|e| e.into_inner());
        let out = change(&mut routines);
        let text = routines.to_json();
        let number = self.inner.changes.fetch_add(1, Ordering::SeqCst) + 1;
        drop(routines);
        if let Some(saves) = &self.inner.saves {
            let _ = saves.send(Save::Text(number, text));
        }
        self.poke();
        out
    }

    /// Waits (at most `wait`) until what was changed so far is written; whether it was.
    pub fn flush(&self, wait: Duration) -> bool {
        let Some(saves) = &self.inner.saves else { return true };
        let (done, waiting) = mpsc::channel();
        saves.send(Save::Flush(done)).is_ok() && waiting.recv_timeout(wait).is_ok()
    }

    /// The timer looks again now.
    pub fn poke(&self) {
        if let Some(poke) = &*self.inner.poke.lock().unwrap_or_else(|e| e.into_inner()) {
            let _ = poke.send(());
        }
    }

    /// Routine `id` starts running: false if it is already.
    pub fn start(&self, id: &str) -> bool {
        self.inner.running.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_owned())
    }

    /// Routine `id` is done running.
    pub fn stop(&self, id: &str) {
        self.inner.running.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    pub fn running(&self) -> HashSet<String> {
        self.inner.running.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The Mac woke at `now`: the timer looks again, catch-up once the network settled.
    pub fn woke(&self, now: i64) {
        *self.inner.woke.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
        self.poke();
    }

    fn woke_at(&self) -> Option<i64> {
        *self.inner.woke.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Routine `id`'s run can be stopped by `stopper`; false once Ailfred is quitting (the
    /// run is to stop at once).
    fn track(&self, id: &str, stopper: Stopper) -> bool {
        self.inner.runs.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_owned(), stopper);
        !self.inner.quitting.load(Ordering::SeqCst)
    }

    fn untrack(&self, id: &str) {
        self.inner.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// Ailfred quits: every run going now is stopped (pi's abort, then SIGTERM and SIGKILL to
    /// its group), waiting `wait` at most for them all; none starts after. Whether all are gone.
    pub fn stop_runs(&self, wait: Duration) -> bool {
        self.inner.quitting.store(true, Ordering::SeqCst);
        let stoppers: Vec<Stopper> = self.inner.runs.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
        // All told first, then waited for together.
        for stopper in &stoppers {
            stopper.stop(Duration::ZERO);
        }
        let end = Instant::now() + wait;
        stoppers.iter().all(|stopper| stopper.stop(end.saturating_duration_since(Instant::now())))
    }
}

/// The routines to start at `now`, with the day of the slot each runs for: those due
/// ([`Routine::due`]: on, and a slot not run yet) and not running. None while the connected apps
/// are off (`connected`): a routine has nothing to read then.
///
/// None either for [`schedule::SETTLE`] after the Mac woke (`woke`): a run started before its
/// network is back would fail.
pub fn due_now(routines: &Routines, zone: &dyn Zone, now: i64, connected: bool, running: &HashSet<String>, woke: Option<i64>) -> Vec<(String, Day)> {
    if !connected || schedule::settling(woke, now) {
        return Vec::new();
    }
    routines.list.iter().filter(|r| !running.contains(&r.id)).filter_map(|r| Some((r.id.clone(), r.due(zone, now)?.0))).collect()
}

/// How long the timer sleeps after `now`: until the next run, or the end of the settle after a
/// wake (`woke`), a minute at most, a second at least.
pub fn wait(routines: &Routines, zone: &dyn Zone, now: i64, woke: Option<i64>) -> Duration {
    let settled = woke.map(|woke| woke + schedule::SETTLE).filter(|_| schedule::settling(woke, now));
    let next = routines.list.iter().filter_map(|r| r.next(zone, now)).filter(|&at| at > now).chain(settled).min();
    next.map_or(TICK, |at| Duration::from_secs((at - now).clamp(1, TICK.as_secs() as i64) as u64))
}

/// Starts the timer: a thread that, whenever it wakes, starts what's due through `on_due` (the
/// routine's id), its slot taken first so it can't run twice, even if Ailfred quits mid-run.
/// `connected` says whether the connected apps are on.
pub fn start_timer(shared: Shared, connected: impl Fn() -> bool + Send + 'static, on_due: impl Fn(String) + Send + 'static) {
    let (poke, woken) = mpsc::channel();
    *shared.inner.poke.lock().unwrap_or_else(|e| e.into_inner()) = Some(poke);
    std::thread::spawn(move || {
        loop {
            let now = history::now_secs() as i64;
            for (id, day) in due_now(&shared.get(), &Local, now, connected(), &shared.running(), shared.woke_at()) {
                eprintln!("Ailfred: routine {id} is due ({day})");
                shared.update(|routines| {
                    if let Some(routine) = routines.get_mut(&id) {
                        routine.take_slot(day);
                    }
                });
                on_due(id);
            }
            let sleep = wait(&shared.get(), &Local, history::now_secs() as i64, shared.woke_at());
            if let Err(mpsc::RecvTimeoutError::Disconnected) = woken.recv_timeout(sleep) {
                std::thread::sleep(sleep);
            }
        }
    });
}

/// What a run of `routine` at `now` is told: when it is, then its instructions.
pub fn prompt(routine: &Routine, zone: &dyn Zone, now: i64) -> String {
    let (day, minute) = schedule::local(zone, now);
    let offset = zone.offset(now);
    let sign = if offset < 0 { '-' } else { '+' };
    let (hours, minutes) = (offset.abs() / 3600, offset.abs() % 3600 / 60);
    format!(
        "It is {} {}, {:02}:{:02} on the user's Mac (UTC{sign}{hours:02}:{minutes:02}).\n\n{}",
        day.label(),
        day.year,
        minute / 60,
        minute % 60,
        routine.instructions
    )
}

/// Runs `routine` now (`now`), its pi's folders under `data` and the user's setup in `home`;
/// blocks until it's over (at most [`TIME_LIMIT`] and a grace), or `shared` stops it
/// ([`Shared::stop_runs`]). One without instructions, or with the connected apps off, fails at
/// once, saying why.
pub fn execute(shared: &Shared, routine: &Routine, data: &Path, home: &Path, now: i64) -> Finished {
    let failed = |reason: String| Finished { outcome: Outcome::Failed, reason, tokens: 0, events: Vec::new(), transient: false };
    if routine.instructions.trim().is_empty() {
        return failed("It has no instructions: write them in Settings › Routines.".into());
    }
    let Some(pi) = crate::pi_setup::pi_binary(home) else { return failed("pi isn't installed (~/.pi/agent/bin/pi, or set AILFRED_PI).".into()) };
    match crate::pi_setup::routine(&pi, data, home, routine.model_or_cheap()) {
        Ok((command, requirement)) => {
            eprintln!("Ailfred: routine {} runs on {}", routine.id, routine.model_or_cheap());
            let limits = Limits { budget: routine.budget, output: run::OUTPUT_CAP, time: TIME_LIMIT, guard: run::GUARD_TIME, grace: GRACE };
            let run = match run::Run::start(&command, requirement, &prompt(routine, &Local, now), limits) {
                Ok(run) => run,
                Err(finished) => return finished,
            };
            if !shared.track(&routine.id, run.stopper()) {
                // Ailfred is quitting: dropped, its pi stopped at once.
                drop(run);
                shared.untrack(&routine.id);
                return failed(run::QUIT.into());
            }
            let finished = run.wait();
            shared.untrack(&routine.id);
            finished
        }
        Err(why) => failed(why),
    }
}

/// "Morning brief — Wed 25 Nov": the routine's name and the day of the run at `at`.
pub fn title(routine: &Routine, zone: &dyn Zone, at: i64) -> String {
    format!("{} — {}", routine.name, schedule::local(zone, at).0.label())
}

/// What a run of `routine` at `at` (`by_hand`: Run now) is saved as: conversation `id` of its
/// own, its one message the routine and when, its reply what pi said (its steps too) and, when
/// it didn't end well, why. Marked as the routine's ([`history::Saved::routine`]).
pub fn delivery(routine: &Routine, finished: &Finished, at: i64, by_hand: bool, zone: &dyn Zone, id: String) -> history::Snapshot {
    let how = if by_hand { "run now" } else { "on its schedule" };
    let text = format!("{}, {how} at {}", routine.name, schedule::describe(zone, at));
    let mut reply = crate::reply::Reply::new(0, text.clone());
    let now = Instant::now();
    for event in finished.events.iter().cloned() {
        reply.apply(event, now);
    }
    if finished.outcome != Outcome::Ok || reply.streaming() {
        let why = if finished.reason.is_empty() { "it didn't finish." } else { finished.reason.as_str() };
        let what = match finished.outcome {
            Outcome::OverBudget => "went over budget",
            Outcome::TimedOut => "timed out",
            Outcome::Ok | Outcome::Failed => "failed",
        };
        reply.apply(crate::reply::Event::Fail(format!("The routine {what}: {why}")), now);
    }
    let saved_reply = history::saved_reply(&reply, &id, &history::run_id(&id, 0));
    let saved = history::Saved {
        version: history::VERSION,
        id,
        created: at.max(0) as u64,
        updated: history::now_secs(),
        title: Some(title(routine, zone, at)),
        title_by_user: true,
        session: None,
        messages: vec![history::SavedMessage { text, pngs: Vec::new(), reply: Some(saved_reply) }],
        routine: Some(routine.id.clone()),
    };
    history::Snapshot { saved, pngs: Vec::new() }
}

/// The notification for a run of `routine` saved as `title`: its title and what to say.
pub fn notice(routine: &Routine, finished: &Finished, title: &str) -> (String, String) {
    let body = match finished.outcome {
        Outcome::Ok => format!("Your {} is ready: open it from Ailfred in the menu bar.", routine.name.to_lowercase()),
        outcome => {
            let mut label = outcome.label().to_owned();
            label[..1].make_ascii_uppercase();
            format!("{label}: {}", finished.reason)
        }
    };
    (title.to_owned(), body)
}

/// AppleScript that shows a notification from Ailfred with `subtitle` and `body`.
pub fn notification_script(subtitle: &str, body: &str) -> String {
    // One line each, quoted for AppleScript; control characters as spaces.
    let quoted = |text: &str| {
        let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let cut: String = flat.chars().take(240).collect();
        format!("\"{}\"", cut.replace('\\', "\\\\").replace('"', "\\\""))
    };
    format!("display notification {} with title \"Ailfred\" subtitle {}", quoted(body), quoted(subtitle))
}

/// Shows a notification (`osascript`, off the main thread). It's macOS's for the script, so
/// clicking it opens nothing of Ailfred's; the menu bar's mark and Recent lead to the brief.
pub fn notify(subtitle: &str, body: &str) {
    let script = notification_script(subtitle, body);
    std::thread::spawn(move || match std::process::Command::new("/usr/bin/osascript").arg("-e").arg(&script).output() {
        Ok(out) if !out.status.success() => eprintln!("Ailfred: the routine's notification failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
        Err(e) => eprintln!("Ailfred: the routine's notification failed: {e}"),
        Ok(_) => {}
    });
}
