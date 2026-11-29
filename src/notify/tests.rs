use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use objc2_user_notifications::UNNotificationDismissActionIdentifier;

use super::*;

type Answer = Box<dyn FnOnce(Asked) + Send>;

/// macOS's notification centre as a test stands in for it: what the user said, what asking
/// comes to (None: the answer waits in `later` until the test gives it), and what it was
/// asked, shown and cleared.
struct Fake {
    allowed: Allowed,
    asking: Option<Asked>,
    later: Mutex<Option<Answer>>,
    asked: AtomicUsize,
    posted: Mutex<Vec<Notice>>,
    removed: Mutex<Vec<String>>,
}

impl Fake {
    fn new(allowed: Allowed, would_allow: bool) -> Arc<Fake> {
        Fake::asking(allowed, Some(Ok(would_allow)))
    }

    fn asking(allowed: Allowed, asking: Option<Asked>) -> Arc<Fake> {
        Arc::new(Fake { allowed, asking, later: Mutex::default(), asked: AtomicUsize::new(0), posted: Mutex::default(), removed: Mutex::default() })
    }

    /// The user answers the question that's waiting.
    fn answer(&self, asked: Asked) {
        let answer = self.later.lock().unwrap().take().expect("a question waiting");
        answer(asked);
    }
}

impl Center for Fake {
    fn allowed(&self, answer: Box<dyn FnOnce(Allowed) + Send>) {
        answer(self.allowed)
    }

    fn ask(&self, answer: Answer) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        match self.asking.clone() {
            Some(asked) => answer(asked),
            None => *self.later.lock().unwrap() = Some(answer),
        }
    }

    fn post(&self, notice: &Notice) {
        self.posted.lock().unwrap().push(notice.clone());
    }

    fn remove(&self, conversation: &str) {
        self.removed.lock().unwrap().push(conversation.into());
    }
}

/// What was kept of the calls a notifier made.
type Kept<T> = Arc<Mutex<Vec<T>>>;

/// A notifier on `center` (None: outside an app bundle), with what went through the script and
/// what it heard of the user's answer.
fn notifier(center: Option<Arc<Fake>>) -> (Notifier, Kept<Notice>, Kept<Allowed>) {
    notifier_on(center, Arc::new(|job| job()))
}

/// `notifier`, its main-thread jobs run by `main`.
fn notifier_on(center: Option<Arc<Fake>>, main: Main) -> (Notifier, Kept<Notice>, Kept<Allowed>) {
    let (scripted, heard) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (s, h) = (scripted.clone(), heard.clone());
    let center = center.map(|c| c as Arc<dyn Center>);
    let notifier = Notifier::new(center, Arc::new(move |n: &Notice| s.lock().unwrap().push(n.clone())), Arc::new(move |a| h.lock().unwrap().push(a)), main);
    (notifier, scripted, heard)
}

fn brief() -> Notice {
    Notice { title: "Morning brief — Wed 25 Nov".into(), body: "Your morning brief is ready.".into(), conversation: "20261125-083000-ab12".into() }
}

fn digest() -> Notice {
    Notice { title: "Inbox digest — Wed 25 Nov".into(), body: "Your inbox digest is ready.".into(), conversation: "20261125-083100-cd34".into() }
}

#[test]
fn notices_due_while_macos_is_asking_wait_for_its_one_answer_on_the_main_thread_and_show_once_allowed() {
    let center = Fake::asking(Allowed::NotAsked, None);
    let jobs: Kept<Box<dyn FnOnce() + Send>> = Arc::default();
    let kept = jobs.clone();
    let (n, scripted, heard) = notifier_on(Some(center.clone()), Arc::new(move |job| kept.lock().unwrap().push(job)));
    n.notify(brief());
    n.notify(digest());
    assert_eq!(center.asked.load(Ordering::SeqCst), 1, "one question at a time");
    assert!(center.posted.lock().unwrap().is_empty(), "nothing shows before the user answers");
    center.answer(Ok(true));
    assert!(center.posted.lock().unwrap().is_empty() && heard.lock().unwrap().is_empty(), "the answer is handled on the main thread");
    let waiting: Vec<_> = std::mem::take(&mut *jobs.lock().unwrap());
    assert_eq!(waiting.len(), 1);
    waiting.into_iter().for_each(|job| job());
    assert_eq!(*center.posted.lock().unwrap(), [brief(), digest()]);
    assert_eq!(*heard.lock().unwrap(), [Allowed::Yes]);
    assert!(scripted.lock().unwrap().is_empty());
}

#[test]
fn notices_waiting_on_the_question_are_dropped_when_the_user_turns_them_down() {
    let center = Fake::asking(Allowed::NotAsked, None);
    let (n, scripted, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    n.notify(digest());
    center.answer(Ok(false));
    assert_eq!(center.asked.load(Ordering::SeqCst), 1);
    assert!(center.posted.lock().unwrap().is_empty());
    assert!(scripted.lock().unwrap().is_empty());
    assert_eq!(*heard.lock().unwrap(), [Allowed::No]);
}

#[test]
fn asking_that_fails_isnt_a_no_its_notices_go_through_the_script_and_macos_isnt_asked_again_that_run() {
    let center = Fake::asking(Allowed::NotAsked, Some(Err("Notifications are not allowed for this application".into())));
    let (n, scripted, heard) = notifier(Some(center.clone()));
    n.notify(brief());
    assert_eq!(*scripted.lock().unwrap(), [brief()], "shown, as Script Editor's");
    assert_eq!(*heard.lock().unwrap(), [Allowed::Failed], "not the user's answer");
    n.notify(digest());
    assert_eq!(center.asked.load(Ordering::SeqCst), 1, "asked once that run");
    assert_eq!(*scripted.lock().unwrap(), [brief(), digest()]);
    assert!(center.posted.lock().unwrap().is_empty());
}

#[test]
fn opening_a_conversation_takes_its_notification_out_of_notification_center() {
    let center = Fake::new(Allowed::Yes, true);
    let (n, _, _) = notifier(Some(center.clone()));
    n.opened("20261125-083000-ab12");
    assert_eq!(*center.removed.lock().unwrap(), ["20261125-083000-ab12"], "posted under the conversation's id");
    let (n, _, _) = notifier(None);
    n.opened("20261125-083000-ab12");
}

#[test]
fn a_click_that_comes_before_the_app_is_ready_opens_once_it_is() {
    let opened: Kept<Option<String>> = Arc::default();
    let mut clicks = Clicks::default();
    assert!(clicks.click(Some("20261125-083000-ab12".into())).is_none(), "no handler yet: it waits");
    let kept = opened.clone();
    let (to, waiting) = clicks.connect(Arc::new(move |c| kept.lock().unwrap().push(c)));
    waiting.into_iter().for_each(|c| to(c));
    let (to, c) = clicks.click(None).expect("a handler now");
    to(c);
    assert_eq!(*opened.lock().unwrap(), [Some("20261125-083000-ab12".to_string()), None]);
}

#[test]
fn only_a_click_on_the_notification_itself_opens_it_not_dismissing_it() {
    // SAFETY: UserNotifications' constant strings.
    let (default, dismiss) = unsafe { (UNNotificationDefaultActionIdentifier, UNNotificationDismissActionIdentifier) };
    assert!(opens(default));
    assert!(!opens(dismiss));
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
