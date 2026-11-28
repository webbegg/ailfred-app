use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

/// macOS's notification centre as a test stands in for it: what the user said, what they'd
/// say if asked, and what it was asked and shown.
struct Fake {
    allowed: Allowed,
    would_allow: bool,
    asked: AtomicUsize,
    posted: Mutex<Vec<Notice>>,
}

impl Fake {
    fn new(allowed: Allowed, would_allow: bool) -> Arc<Fake> {
        Arc::new(Fake { allowed, would_allow, asked: AtomicUsize::new(0), posted: Mutex::default() })
    }
}

impl Center for Fake {
    fn allowed(&self, answer: Box<dyn FnOnce(Allowed) + Send>) {
        answer(self.allowed)
    }

    fn ask(&self, answer: Box<dyn FnOnce(bool) + Send>) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        answer(self.would_allow)
    }

    fn post(&self, notice: &Notice) {
        self.posted.lock().unwrap().push(notice.clone());
    }
}

/// What was kept of the calls a notifier made.
type Kept<T> = Arc<Mutex<Vec<T>>>;

/// A notifier on `center` (None: outside an app bundle), with what went through the script and
/// what it heard of the user's answer.
fn notifier(center: Option<Arc<Fake>>) -> (Notifier, Kept<Notice>, Kept<Allowed>) {
    let (scripted, heard) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (s, h) = (scripted.clone(), heard.clone());
    let center = center.map(|c| c as Arc<dyn Center>);
    let notifier = Notifier::new(center, Arc::new(move |n: &Notice| s.lock().unwrap().push(n.clone())), Arc::new(move |a| h.lock().unwrap().push(a)));
    (notifier, scripted, heard)
}

fn brief() -> Notice {
    Notice { title: "Morning brief — Wed 25 Nov".into(), body: "Your morning brief is ready.".into(), conversation: "20261125-083000-ab12".into() }
}

#[test]
fn only_a_process_in_an_app_bundle_with_an_id_counts_as_bundled() {
    assert!(is_app(Some("com.ailfred"), "/Users/x/Applications/Ailfred.app"));
    assert!(is_app(Some("com.ailfred.dev"), "/Users/x/Applications/Ailfred Dev.app"), "either channel");
    assert!(!is_app(None, "/Users/x/Applications/Ailfred.app"), "no id: the framework would throw");
    assert!(!is_app(Some(""), "/Users/x/Applications/Ailfred.app"));
    assert!(!is_app(None, "/Users/x/project/target/debug"), "cargo run");
    assert!(!is_app(Some("com.ailfred"), "/Users/x/project/target/debug/deps"), "an id but no .app");
    assert!(!bundled(), "the tests themselves never touch the framework");
}

#[test]
fn bundled_and_allowed_a_notice_is_ailfreds_own() {
    let center = Fake::new(Allowed::Yes, true);
    let (n, scripted, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    assert_eq!(*center.posted.lock().unwrap(), [brief()]);
    assert_eq!(center.asked.load(Ordering::SeqCst), 0, "asked already");
    assert!(scripted.lock().unwrap().is_empty(), "no Script Editor notification besides");
    assert_eq!(*heard.lock().unwrap(), [Allowed::Yes]);
}

#[test]
fn bundled_and_denied_a_notice_shows_nothing_not_even_through_the_script() {
    let center = Fake::new(Allowed::No, true);
    let (n, scripted, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    assert!(center.posted.lock().unwrap().is_empty());
    assert_eq!(center.asked.load(Ordering::SeqCst), 0, "macOS asks once; after, it's System Settings");
    assert!(scripted.lock().unwrap().is_empty());
    assert_eq!(*heard.lock().unwrap(), [Allowed::No], "Settings hears they're off");
}

#[test]
fn the_first_notice_asks_and_shows_only_once_allowed() {
    let center = Fake::new(Allowed::NotAsked, true);
    let (n, scripted, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    assert_eq!(center.asked.load(Ordering::SeqCst), 1);
    assert_eq!(*center.posted.lock().unwrap(), [brief()]);
    assert_eq!(*heard.lock().unwrap(), [Allowed::Yes]);

    let center = Fake::new(Allowed::NotAsked, false);
    let (n, _, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    assert_eq!(center.asked.load(Ordering::SeqCst), 1);
    assert!(center.posted.lock().unwrap().is_empty(), "turned down");
    assert!(scripted.lock().unwrap().is_empty());
    assert_eq!(*heard.lock().unwrap(), [Allowed::No]);
}

#[test]
fn checking_asks_nothing_and_tells_what_the_user_said() {
    let center = Fake::new(Allowed::No, true);
    let (n, _, heard) = notifier(Some(center.clone()));
    n.check();
    assert_eq!(center.asked.load(Ordering::SeqCst), 0);
    assert!(center.posted.lock().unwrap().is_empty());
    assert_eq!(*heard.lock().unwrap(), [Allowed::No]);
    let (n, _, heard) = notifier(None);
    n.check();
    assert!(heard.lock().unwrap().is_empty(), "outside a bundle there's nothing to say");
}

#[test]
fn outside_an_app_bundle_a_notice_goes_through_the_script() {
    let (n, scripted, heard) = notifier(None);
    n.notify(brief());
    assert_eq!(*scripted.lock().unwrap(), [brief()]);
    assert!(heard.lock().unwrap().is_empty());
}

#[test]
fn the_script_quotes_the_notice_for_applescript() {
    let script = notification_script("Say \"hi\" \\ there", "line one\nline two");
    assert_eq!(script, "display notification \"line one line two\" with title \"Ailfred\" subtitle \"Say \\\"hi\\\" \\\\ there\"");
}

fn scratch(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("ailfred-notify-{}-{}-{name}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Conversation `id` saved in `dir`, as a routine's run is.
fn saved(dir: &std::path::Path, id: &str) {
    let routine = ailfred_core::routine::Routine::morning_brief();
    let finished = ailfred_core::routine::run::Finished { outcome: ailfred_core::routine::Outcome::Ok, reason: String::new(), tokens: 10, events: vec![crate::reply::Event::Text("Hi".into())], transient: false };
    let snapshot = crate::routines::delivery(&routine, &finished, 1_795_000_000, false, &ailfred_core::routine::schedule::Local, id.into());
    crate::history::write_snapshot(dir, &snapshot).unwrap();
}

#[test]
fn a_notices_user_info_carries_its_conversation_and_a_click_on_it_opens_that_conversation() {
    let dir = scratch("click");
    let notice = brief();
    saved(&dir, &notice.conversation);
    let info = user_info(&notice);
    let clicked = conversation_in(&info);
    assert_eq!(clicked.as_deref(), Some("20261125-083000-ab12"));
    match opening(&dir, clicked.as_deref()) {
        Open::Conversation(loaded) => assert_eq!(loaded.id, notice.conversation),
        Open::Chat => panic!("the conversation is there"),
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_click_on_a_conversation_thats_gone_or_unnamed_opens_the_chat() {
    let dir = scratch("gone");
    saved(&dir, "20261125-083000-ab12");
    assert!(matches!(opening(&dir, Some("20261124-083000-zz99")), Open::Chat), "deleted since");
    assert!(matches!(opening(&dir, Some("../../etc/passwd")), Open::Chat));
    assert!(matches!(opening(&dir, None), Open::Chat), "someone else's user info");
    let info = objc2_foundation::NSDictionary::<objc2::runtime::AnyObject, objc2::runtime::AnyObject>::new();
    assert_eq!(conversation_in(&info), None);
    let _ = std::fs::remove_dir_all(dir);
}
