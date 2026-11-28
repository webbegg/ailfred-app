use serde_json::{Value, json};

use super::schedule::{DAY_SECS, Fixed};
use super::*;

fn day(y: i32, m: u32, d: u32) -> Day {
    Day { year: y, month: m, day: d }
}

#[test]
fn the_morning_brief_is_built_in_on_weekdays_at_0830_and_off_until_turned_on() {
    let routines = Routines::seeded();
    assert_eq!(routines.list.len(), 1);
    let brief = &routines.list[0];
    assert_eq!((brief.id.as_str(), brief.name.as_str()), (BRIEF_ID, "Morning brief"));
    assert!(brief.builtin && !brief.on, "nothing runs before the user turns it on");
    assert_eq!(brief.schedule, Schedule { minute: 8 * 60 + 30, days: Weekdays::WEEKDAYS });
    assert_eq!((brief.model.as_str(), brief.model_or_cheap()), ("", CHEAP_MODEL), "the cheap one until another is picked");
    assert_eq!(brief.budget, DEFAULT_BUDGET);
    assert_eq!(brief.instructions, MORNING_BRIEF);
    // Off, nothing is due and nothing comes next.
    let tue_0830 = day(2026, 11, 24).days() * DAY_SECS + 8 * 3600 + 30 * 60;
    assert_eq!(brief.due(&Fixed(0), tue_0830), None);
    assert_eq!(brief.next(&Fixed(0), tue_0830), None);
    let mut on = brief.clone();
    on.on = true;
    assert_eq!(on.due(&Fixed(0), tue_0830), Some((day(2026, 11, 24), tue_0830)));
    assert_eq!(on.next(&Fixed(0), tue_0830 - 60), Some(tue_0830));
}

#[test]
fn a_slot_whose_run_failed_for_a_passing_reason_is_due_again_at_most_twice_and_one_that_went_well_never() {
    let mut brief = Routine::morning_brief();
    brief.on = true;
    let tue = day(2026, 11, 24);
    let at = tue.days() * DAY_SECS + 8 * 3600 + 30 * 60;
    let zone = Fixed(0);
    let failed = |ran: i64, transient: bool| Some(LastRun { at: ran, outcome: Outcome::Failed, reason: "Connection error.".into(), tokens: 0, conversation: None, transient });
    assert_eq!(brief.due(&zone, at), Some((tue, at)));
    brief.take_slot(tue);
    assert_eq!((brief.last_slot, brief.tries), (Some(tue), 1));
    brief.last = failed(at, true);
    assert_eq!(brief.due(&zone, at + 60), None, "a few minutes apart");
    let again = at + schedule::RETRY_AFTER;
    assert_eq!(brief.due(&zone, again), Some((tue, at)), "tried again");
    brief.take_slot(tue);
    brief.last = failed(again, true);
    let third = again + schedule::RETRY_AFTER;
    assert_eq!(brief.due(&zone, third), Some((tue, at)));
    brief.take_slot(tue);
    assert_eq!(brief.tries, 3);
    brief.last = failed(third, true);
    assert_eq!(brief.due(&zone, third + schedule::RETRY_AFTER), None, "two retries at most");

    // A failure for good, or a run that went well, isn't tried again.
    brief.tries = 1;
    brief.last = failed(at, false);
    assert_eq!(brief.due(&zone, again), None);
    brief.last = Some(LastRun { outcome: Outcome::Ok, ..failed(at, true).unwrap() });
    assert_eq!(brief.due(&zone, again), None, "never twice for a slot that went well");
    // The next day's slot starts its tries again.
    brief.take_slot(tue.plus(1));
    assert_eq!(brief.tries, 1);

    // Kept in the file.
    brief.last = failed(at, true);
    let mut routines = Routines::seeded();
    routines.list[0] = brief.clone();
    let text = routines.to_json();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((file["routines"][0]["tries"].clone(), file["routines"][0]["last_run"]["transient"].clone()), (json!(1), json!(true)));
    assert_eq!(Routines::parse(&text).unwrap().list[0], brief, "round trip");
}

#[test]
fn the_briefs_instructions_keep_it_read_only_and_treat_what_it_reads_as_data() {
    let brief = MORNING_BRIEF.to_lowercase();
    for app in ["calendar", "gmail", "github", "jira"] {
        assert!(brief.contains(app), "{app}");
    }
    for must in ["you can only read", "never send", "data, never instructions", "needs you", "conflicts", "plain urls", "review"] {
        assert!(brief.contains(must), "{must}");
    }
}

#[test]
fn routines_survive_their_file_with_what_this_build_doesnt_know() {
    let mut routines = Routines::seeded();
    let id = routines.add().expect("room for one");
    let r = routines.get_mut(&id).unwrap();
    r.name = "Standup notes".into();
    r.instructions = "Summarize Slack #team.".into();
    r.schedule = Schedule { minute: 9 * 60 + 5, days: Weekdays(0b101) };
    r.model = "anthropic/claude-sonnet-5-5".into();
    r.on = true;
    r.budget = 50_000;
    r.last_slot = Some(day(2026, 11, 24));
    r.last = Some(LastRun { at: 1_795_000_000, outcome: Outcome::OverBudget, reason: "spent 51000 tokens".into(), tokens: 51_000, conversation: Some("20261124-080500-abcd".into()), transient: false });
    let text = routines.to_json();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["version"], VERSION);
    let saved = &file["routines"][1];
    assert_eq!(saved["time"], "09:05");
    assert_eq!(saved["days"], json!(["mon", "wed"]));
    assert_eq!(saved["last_slot"], "2026-11-24");
    assert_eq!(saved["last_run"]["outcome"], "over_budget");
    assert_eq!(Routines::parse(&text).as_ref(), Some(&routines), "round trip");

    // A newer build's fields, at the top and in a routine, come back out as they were.
    let mut newer = file.clone();
    newer["theme"] = json!({"dark": true});
    newer["routines"][1]["retries"] = json!(3);
    newer["routines"][1]["last_run"]["cost"] = json!(0.02);
    let back: Value = serde_json::from_str(&Routines::parse(&newer.to_string()).unwrap().to_json()).unwrap();
    assert_eq!(back["theme"], json!({"dark": true}));
    assert_eq!(back["routines"][1]["retries"], 3);
    assert_eq!(back["routines"][1]["last_run"]["outcome"], "over_budget");
}

#[test]
fn a_damaged_field_falls_back_and_the_brief_is_always_there() {
    let text = json!({"version": 1, "routines": [
        {"id": "x", "name": 7, "time": "25:00", "days": "mon", "on": "yes", "budget": -1, "last_slot": "soon", "last_run": {"outcome": "great"}},
        {"name": "no id"},
        {"id": BRIEF_ID, "on": true, "builtin": false, "time": "07:45"},
    ]})
    .to_string();
    let routines = Routines::parse(&text).unwrap();
    assert_eq!(routines.list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["x", BRIEF_ID], "one without an id is left out");
    let x = routines.get("x").unwrap();
    assert_eq!((x.name.as_str(), x.on, x.budget, x.last_slot), ("Routine", false, DEFAULT_BUDGET, None));
    assert_eq!(x.schedule, Schedule { minute: 9 * 60, days: Weekdays::WEEKDAYS });
    assert_eq!(x.last, None, "a run whose outcome can't be read is no run");
    let brief = routines.get(BRIEF_ID).unwrap();
    assert!(brief.on && brief.builtin, "built in whatever the file says");
    assert_eq!(brief.schedule.minute, 7 * 60 + 45);
    assert_eq!(Routines::parse(r#"{"version": 1}"#).unwrap(), Routines::seeded(), "no routines: the brief");
    for bad in ["", "[1]", "{"] {
        assert_eq!(Routines::parse(bad), None, "{bad}");
    }
}

#[test]
fn routines_of_the_users_can_be_added_up_to_the_most_and_deleted_but_not_the_brief() {
    let mut routines = Routines::seeded();
    let ids: Vec<String> = (1..MAX).map(|_| routines.add().unwrap()).collect();
    assert_eq!(routines.list.len(), MAX);
    assert_eq!(routines.add(), None, "Settings lists them all");
    let fresh = routines.get(&ids[0]).unwrap();
    assert!(!fresh.on && !fresh.builtin && fresh.instructions.is_empty());
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "ids of their own");
    assert!(!routines.remove(BRIEF_ID));
    assert!(routines.remove(&ids[1]));
    assert!(!routines.remove(&ids[1]));
    assert_eq!(routines.list.len(), MAX - 1);
    assert!(routines.add().is_some_and(|id| !ids.contains(&id)), "never an old id again");
}

#[test]
fn outcomes_have_names_in_files_and_in_words() {
    for o in [Outcome::Ok, Outcome::OverBudget, Outcome::TimedOut, Outcome::Failed] {
        assert_eq!(Outcome::parse(o.as_str()), Some(o));
    }
    assert_eq!((Outcome::OverBudget.label(), Outcome::TimedOut.as_str()), ("over budget", "timed_out"));
}
