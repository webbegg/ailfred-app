use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ailfred_core::routine::schedule::{DAY_SECS, Fixed};
use ailfred_core::routine::{BRIEF_ID, Day, Outcome, Routine, Routines, run::Finished};

use super::*;
use crate::reply::{Event, Tool};

fn scratch(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("ailfred-routines-{}-{}-{name}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn day(y: i32, m: u32, d: u32) -> Day {
    Day { year: y, month: m, day: d }
}

/// Wed 25 Nov 2026 at `h:min` UTC.
fn wed(h: i64, min: i64) -> i64 {
    day(2026, 11, 25).days() * DAY_SECS + h * 3600 + min * 60
}

fn brief_on() -> Routines {
    let mut routines = Routines::seeded();
    routines.get_mut(BRIEF_ID).unwrap().on = true;
    routines
}

#[test]
fn routines_are_kept_in_their_file_and_one_that_isnt_json_is_moved_aside_not_lost() {
    let dir = scratch("file");
    let path = dir.join("app").join(FILE);
    let shared = Shared::open(path.clone());
    assert_eq!(shared.get(), Routines::seeded(), "no file yet: the brief, off");
    assert!(!path.exists(), "nothing written until something changes");
    shared.update(|r| r.get_mut(BRIEF_ID).unwrap().on = true);
    assert!(shared.flush(Duration::from_secs(5)));
    assert_eq!(std::fs::metadata(&path).map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777).unwrap(), 0o600);
    assert_eq!(Shared::open(path.clone()).get(), brief_on(), "read back");

    std::fs::write(&path, "{ half").unwrap();
    let shared = Shared::open(path.clone());
    assert_eq!(shared.get(), Routines::seeded());
    let aside = dir.join("app").join(format!("{FILE}.unreadable"));
    assert_eq!(std::fs::read_to_string(aside).unwrap(), "{ half", "kept for the user to look at");
}

#[test]
fn only_routines_that_are_on_due_and_not_running_start_and_none_without_connected_apps() {
    let zone = Fixed(3600);
    let at = wed(7, 30);
    let mut routines = brief_on();
    let other = routines.add().unwrap();
    routines.get_mut(&other).unwrap().schedule.minute = 8 * 60 + 30;
    assert_eq!(due_now(&routines, &zone, at, true, &HashSet::new()), [(BRIEF_ID.to_owned(), day(2026, 11, 25))], "the other one is off");
    assert!(due_now(&routines, &zone, at, false, &HashSet::new()).is_empty(), "connected apps off: none runs");
    assert!(due_now(&routines, &zone, at, true, &HashSet::from([BRIEF_ID.to_owned()])).is_empty(), "running already");
    routines.get_mut(BRIEF_ID).unwrap().last_slot = Some(day(2026, 11, 25));
    assert!(due_now(&routines, &zone, at + 60, true, &HashSet::new()).is_empty(), "its slot ran");
}

#[test]
fn the_timer_wakes_for_the_next_run_and_at_least_every_minute() {
    let zone = Fixed(3600);
    let routines = brief_on();
    assert_eq!(wait(&routines, &zone, wed(7, 29)), Duration::from_secs(60));
    assert_eq!(wait(&routines, &zone, wed(7, 30) - 20), Duration::from_secs(20));
    assert_eq!(wait(&Routines::seeded(), &zone, wed(7, 30) - 20), Duration::from_secs(60), "off: just the minute");
}

#[test]
fn a_run_is_told_when_it_is_then_its_instructions() {
    let brief = Routine::morning_brief();
    let prompt = prompt(&brief, &Fixed(3600), wed(7, 30));
    assert!(prompt.starts_with("It is Wed 25 Nov 2026, 08:30 on the user's Mac (UTC+01:00)."), "{prompt}");
    assert!(prompt.ends_with(&brief.instructions));
    assert!(super::prompt(&brief, &Fixed(-(5 * 3600 + 1800)), wed(7, 30)).contains("(UTC-05:30)"));
}

fn finished(outcome: Outcome, reason: &str, events: Vec<Event>) -> Finished {
    Finished { outcome, reason: reason.into(), tokens: 4200, events }
}

fn read_mail() -> Vec<Event> {
    let (tool, target) = crate::pi::step_of("mcp__composio__COMPOSIO_MULTI_EXECUTE_TOOL", &serde_json::json!({}));
    vec![Event::Step { id: 1, tool, target }, Event::StepEnd { id: 1, ok: true }, Event::Text("**Needs you**\n- Reply to Ann".into()), Event::Done]
}

#[test]
fn a_finished_run_is_saved_as_its_own_conversation_titled_by_routine_and_day() {
    let brief = Routine::morning_brief();
    let id = "20261125-073000-0001".to_owned();
    let snapshot = delivery(&brief, &finished(Outcome::Ok, "", read_mail()), wed(7, 30), false, &Fixed(3600), id.clone());
    let saved = &snapshot.saved;
    assert_eq!((saved.id.as_str(), saved.title.as_deref(), saved.routine.as_deref()), (id.as_str(), Some("Morning brief — Wed 25 Nov"), Some(BRIEF_ID)));
    assert!(saved.title_by_user, "no automatic title replaces it");
    assert_eq!(saved.messages.len(), 1);
    assert_eq!(saved.messages[0].text, "Morning brief, on its schedule at Wed 25 Nov 08:30");
    let reply = saved.messages[0].reply.as_ref().unwrap();
    assert_eq!((reply.state, reply.text.as_str()), (crate::history::ReplyState::Done, "**Needs you**\n- Reply to Ann"));
    assert!(!reply.events.is_empty(), "its steps come back too");
    let by_hand = delivery(&brief, &finished(Outcome::Ok, "", read_mail()), wed(7, 30), true, &Fixed(3600), id);
    assert_eq!(by_hand.saved.messages[0].text, "Morning brief, run now at Wed 25 Nov 08:30");

    // Written and read back as any conversation, its reply with its steps.
    let dir = scratch("delivery");
    crate::history::write_snapshot(&dir, &snapshot).unwrap();
    let loaded = crate::history::load(&dir, "20261125-073000-0001").unwrap();
    let (reply, _) = crate::history::read_reply(loaded.messages[0].reply.as_ref().unwrap(), 1, "x", 1);
    assert!(reply.untrusted(), "a connected-apps step");
    assert!(matches!(reply.parts.first(), Some(crate::reply::Part::Agent(a)) if a.steps[0].tool == Tool::Other));
}

#[test]
fn a_run_that_didnt_end_well_leaves_a_short_entry_with_the_reason() {
    let brief = Routine::morning_brief();
    let failed = delivery(&brief, &finished(Outcome::Failed, "Connected apps are off in Settings, so routines don't run.", Vec::new()), wed(7, 30), true, &Fixed(0), "20261125-073000-0002".into());
    let reply = failed.saved.messages[0].reply.as_ref().unwrap();
    assert_eq!(reply.state, crate::history::ReplyState::Failed);
    assert_eq!(reply.error.as_deref(), Some("The routine failed: Connected apps are off in Settings, so routines don't run."));
    let over = delivery(&brief, &finished(Outcome::OverBudget, "It spent 210000 tokens, over its budget of 200000, and was stopped.", vec![Event::Text("Partial".into())]), wed(7, 30), false, &Fixed(0), "20261125-073000-0003".into());
    let reply = over.saved.messages[0].reply.as_ref().unwrap();
    assert_eq!((reply.state, reply.text.as_str()), (crate::history::ReplyState::Failed, "Partial"), "what came stays");
    assert!(reply.error.as_deref().is_some_and(|e| e.starts_with("The routine went over budget: ")), "{:?}", reply.error);
}

#[test]
fn the_notification_says_what_came_and_quotes_its_text_for_applescript() {
    let brief = Routine::morning_brief();
    let (title, body) = notice(&brief, &finished(Outcome::Ok, "", read_mail()), "Morning brief — Wed 25 Nov");
    assert_eq!(title, "Morning brief — Wed 25 Nov");
    assert!(body.contains("menu bar"), "{body}");
    let (_, body) = notice(&brief, &finished(Outcome::TimedOut, "It ran for more than 10 min and was stopped.", Vec::new()), "x");
    assert!(body.starts_with("Timed out: It ran for more than 10 min"), "{body}");
    let script = notification_script("Say \"hi\" \\ there", "line one\nline two");
    assert_eq!(script, "display notification \"line one line two\" with title \"Ailfred\" subtitle \"Say \\\"hi\\\" \\\\ there\"");
}

/// Run now of the brief with the real pi, as Ailfred runs it, in a scratch copy of its layout
/// (the user's sign-ins and default model linked in; no Composio sign-in there, so its apps can't
/// be reached): `cargo test real_pi_runs_the_brief -- --ignored --nocapture`.
#[test]
#[ignore = "talks to the real pi and its model"]
fn real_pi_runs_the_brief_read_only_in_a_scratch_layout() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let data = scratch("real-pi").join("pi");
    crate::pi_setup::connections::set(&data, true).expect("connected apps on, in the scratch layout");
    let brief = Routine::morning_brief();
    let at = crate::history::now_secs() as i64;
    let started = std::time::Instant::now();
    let done = execute(&brief, &data, &home, at);
    eprintln!("outcome {:?}, {} tokens, {:?}: {}", done.outcome, done.tokens, started.elapsed(), done.reason);
    let steps: Vec<&String> = done.events.iter().filter_map(|e| if let Event::Step { target, .. } = e { Some(target) } else { None }).collect();
    eprintln!("steps: {steps:?}");
    let text: String = done.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
    eprintln!("--- reply ---\n{text}\n---");
    let snapshot = delivery(&brief, &done, at, true, &ailfred_core::routine::schedule::Local, crate::history::new_id());
    crate::history::write_snapshot(&data.join("conversations"), &snapshot).unwrap();
    assert_ne!(done.reason, ailfred_core::routine::run::NO_GUARD, "the guard loaded");
    assert!(matches!(done.outcome, Outcome::Ok | Outcome::OverBudget), "{done:?}");
}

#[test]
fn a_routine_without_instructions_or_connected_apps_fails_saying_why_and_runs_nothing() {
    let mut empty = Routine::custom("routine-1");
    empty.on = true;
    let home = scratch("home");
    let done = execute(&empty, &home.join("data"), &home, wed(7, 30));
    assert_eq!(done.outcome, Outcome::Failed);
    assert!(done.reason.contains("no instructions"), "{}", done.reason);
    assert!(!home.join("data").exists(), "nothing set up");
}
