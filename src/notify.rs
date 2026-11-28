//! Ailfred's notifications (`docs/routines.md`, Delivery): a routine's result, shown as Ailfred's
//! own through UserNotifications (`UNUserNotificationCenter`) in the bundled app, its click
//! opening that conversation in the chat. macOS asks the user the first time one is due
//! ([`Notifier::notify`]), never at launch; turned down, nothing shows and Settings › Routines
//! says so ([`Notifier`]'s `heard`).
//!
//! The framework throws in a process that isn't an `.app` with a bundle id (`cargo run`, the
//! tests), so there ([`bundled`] false) it's never touched and a notice goes through
//! `osascript` instead, as Script Editor's. macOS's side is behind [`Center`], which tests
//! stand in for; the banner itself and its click are checked by hand with a built bundle.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, Once};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_foundation::{NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

#[cfg(test)]
mod tests;

/// System Settings › Notifications, where the user turns Ailfred's back on.
pub const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension";
/// The `userInfo` key holding the conversation a notification is about.
pub const CONVERSATION_KEY: &str = "conversation";

/// A notification: its title, what it says, and the conversation a click opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub conversation: String,
}

/// What the user said to Ailfred's notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allowed {
    /// Never asked: macOS asks once, the first time one is due.
    NotAsked,
    Yes,
    /// Turned down, or turned off in System Settings.
    No,
}

/// macOS's notification centre for this app (UserNotifications'; a stand-in in tests). Its
/// answers may come on any thread.
pub trait Center: Send + Sync {
    /// What the user said so far; asks nothing.
    fn allowed(&self, answer: Box<dyn FnOnce(Allowed) + Send>);
    /// Asks the user (alerts and sound): whether they allowed it.
    fn ask(&self, answer: Box<dyn FnOnce(bool) + Send>);
    /// Shows `notice` as Ailfred's.
    fn post(&self, notice: &Notice);
}

type Script = Arc<dyn Fn(&Notice) + Send + Sync>;
type Heard = Arc<dyn Fn(Allowed) + Send + Sync>;

/// Shows notices: through `center` (None outside an app bundle: through `script`), telling
/// `heard` what the user said each time it's learned.
#[derive(Clone)]
pub struct Notifier {
    center: Option<Arc<dyn Center>>,
    script: Script,
    heard: Heard,
}

impl Notifier {
    pub fn new(center: Option<Arc<dyn Center>>, script: Script, heard: Heard) -> Notifier {
        Notifier { center, script, heard }
    }

    /// This process's: UserNotifications in an app bundle, `osascript` outside one.
    pub fn for_this_process(heard: impl Fn(Allowed) + Send + Sync + 'static) -> Notifier {
        let center = bundled().then(|| Arc::new(Native) as Arc<dyn Center>);
        eprintln!("Ailfred: notifications through {}", if center.is_some() { "UserNotifications" } else { "osascript (not an app bundle)" });
        Notifier::new(center, Arc::new(run_script), Arc::new(heard))
    }

    /// Shows `notice`: allowed, as Ailfred's; never asked, once macOS has asked and the user
    /// allowed it; turned down, not at all.
    pub fn notify(&self, notice: Notice) {
        let Some(center) = self.center.clone() else {
            (self.script)(&notice);
            return;
        };
        let heard = self.heard.clone();
        let asking = center.clone();
        center.allowed(Box::new(move |allowed| match allowed {
            Allowed::Yes => {
                heard(Allowed::Yes);
                asking.post(&notice);
            }
            Allowed::No => {
                eprintln!("Ailfred: notifications are off for Ailfred in System Settings; none shown");
                heard(Allowed::No);
            }
            Allowed::NotAsked => {
                let center = asking.clone();
                asking.ask(Box::new(move |yes| {
                    eprintln!("Ailfred: notifications {}", if yes { "allowed" } else { "turned down" });
                    heard(if yes { Allowed::Yes } else { Allowed::No });
                    if yes {
                        center.post(&notice);
                    }
                }));
            }
        }));
    }

    /// Tells `heard` what the user said, asking nothing (Settings opening); nothing outside a
    /// bundle.
    pub fn check(&self) {
        if let Some(center) = &self.center {
            let heard = self.heard.clone();
            center.allowed(Box::new(move |allowed| heard(allowed)));
        }
    }
}

/// Whether a process whose main bundle has `id` and lies at `path` is an app UserNotifications
/// works in: an id, and an `.app`.
fn is_app(id: Option<&str>, path: &str) -> bool {
    id.is_some_and(|id| !id.is_empty()) && path.trim_end_matches('/').ends_with(".app")
}

/// Whether this process is a bundled app (`NSBundle.mainBundle`).
pub fn bundled() -> bool {
    let bundle = NSBundle::mainBundle();
    let id = bundle.bundleIdentifier().map(|id| id.to_string());
    is_app(id.as_deref(), &bundle.bundlePath().to_string())
}

/// AppleScript that shows a notification from Ailfred with `subtitle` and `body`.
fn notification_script(subtitle: &str, body: &str) -> String {
    // One line each, quoted for AppleScript; control characters as spaces.
    let quoted = |text: &str| {
        let flat: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let cut: String = flat.chars().take(240).collect();
        format!("\"{}\"", cut.replace('\\', "\\\\").replace('"', "\\\""))
    };
    format!("display notification {} with title \"Ailfred\" subtitle {}", quoted(body), quoted(subtitle))
}

/// Shows `notice` through `osascript`, off the main thread. It's macOS's for the script, so
/// clicking it opens nothing of Ailfred's.
fn run_script(notice: &Notice) {
    let script = notification_script(&notice.title, &notice.body);
    std::thread::spawn(move || match std::process::Command::new("/usr/bin/osascript").arg("-e").arg(&script).output() {
        Ok(out) if !out.status.success() => eprintln!("Ailfred: the notification failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
        Err(e) => eprintln!("Ailfred: the notification failed: {e}"),
        Ok(_) => {}
    });
}

/// The `userInfo` a notice's notification carries: its conversation.
fn user_info(notice: &Notice) -> Retained<NSDictionary<AnyObject, AnyObject>> {
    let (key, value) = (NSString::from_str(CONVERSATION_KEY), NSString::from_str(&notice.conversation));
    let info = NSDictionary::<NSString, NSString>::from_slices(&[&*key], &[&*value]);
    // SAFETY: an NSDictionary of NSStrings is an NSDictionary of objects.
    unsafe { Retained::cast_unchecked(info) }
}

/// The conversation a notification's `info` is about, if it says.
fn conversation_in(info: &NSDictionary<AnyObject, AnyObject>) -> Option<String> {
    let key = NSString::from_str(CONVERSATION_KEY);
    let value = info.objectForKey(&key)?;
    value.downcast::<NSString>().ok().map(|id| id.to_string())
}

/// What a click on a notification about `conversation` opens.
pub enum Open {
    /// That conversation, read from `dir`.
    Conversation(Box<crate::history::Loaded>),
    /// The chat as it is: the conversation is gone (or none was said).
    Chat,
}

/// What a click on a notification about `conversation` opens, its file in `dir`.
pub fn opening(dir: &Path, conversation: Option<&str>) -> Open {
    match conversation.and_then(|id| crate::history::load(dir, id)) {
        Some(loaded) => Open::Conversation(Box::new(loaded)),
        None => Open::Chat,
    }
}

/// UserNotifications' centre, for a bundled app only ([`bundled`]).
struct Native;

/// `once` called at most once, from a block macOS may call on any thread.
fn once<T>(answer: Box<dyn FnOnce(T) + Send>) -> impl Fn(T) {
    let answer = Mutex::new(Some(answer));
    move |value| {
        if let Some(answer) = answer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            answer(value);
        }
    }
}

impl Center for Native {
    fn allowed(&self, answer: Box<dyn FnOnce(Allowed) + Send>) {
        let answer = once(answer);
        let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: macOS hands a valid settings object for the call.
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            answer(match status {
                UNAuthorizationStatus::NotDetermined => Allowed::NotAsked,
                UNAuthorizationStatus::Denied => Allowed::No,
                _ => Allowed::Yes,
            });
        });
        UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&block);
    }

    fn ask(&self, answer: Box<dyn FnOnce(bool) + Send>) {
        let answer = once(answer);
        let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            // SAFETY: null or a valid error for the call.
            if let Some(error) = unsafe { error.as_ref() } {
                eprintln!("Ailfred: asking for notifications failed: {}", error.localizedDescription());
            }
            answer(granted.as_bool());
        });
        UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &block);
    }

    fn post(&self, notice: &Notice) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        // SAFETY: a dictionary of property-list objects (strings), as userInfo must be.
        unsafe { content.setUserInfo(&user_info(notice)) };
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&notice.conversation), &content, None);
        let done = RcBlock::new(|error: *mut NSError| {
            // SAFETY: null or a valid error for the call.
            match unsafe { error.as_ref() } {
                Some(error) => eprintln!("Ailfred: the notification failed: {}", error.localizedDescription()),
                None => eprintln!("Ailfred: notification shown"),
            }
        });
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
}

struct Ivars {
    on_click: Box<dyn Fn(Option<String>) + Send + Sync>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Delegate` doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "AilfredNotificationDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Shown even while Ailfred is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &UNUserNotificationCenter, _notification: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        /// Clicked: its conversation opens.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            let info = response.notification().request().content().userInfo();
            let conversation = conversation_in(&info);
            // Never a panic into UserNotifications.
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("Ailfred: a notification was clicked ({conversation:?})\n").as_bytes());
            (self.ivars().on_click)(conversation);
            done.call(());
        }
    }
);

/// From now on, a click on one of Ailfred's notifications calls `on_click` with its
/// conversation (None: it named none), and they show while Ailfred is in front. Once, on the
/// main thread, in a bundled app only (elsewhere it does nothing).
pub fn listen(on_click: impl Fn(Option<String>) + Send + Sync + 'static) {
    static ONCE: Once = Once::new();
    if MainThreadMarker::new().is_none() || !bundled() {
        return;
    }
    ONCE.call_once(|| {
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc().set_ivars(Ivars { on_click: Box::new(on_click) });
            // SAFETY: NSObject's plain initializer.
            unsafe { msg_send![super(this), init] }
        };
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The centre keeps it weakly: it lives as long as the app.
        std::mem::forget(delegate);
    });
}
