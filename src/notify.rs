//! Ailfred's notifications (`docs/routines.md`, Delivery): a routine's result, shown as Ailfred's
//! own through UserNotifications (`UNUserNotificationCenter`) in the bundled app, its click
//! opening that conversation in the chat. macOS asks the user the first time one is due
//! ([`Notifier::notify`]), one question at a time, never at launch; turned down, nothing shows
//! and Settings › Routines says so ([`Notifier`]'s `heard`); asking failed (an unsigned
//! bundle), that run's notices go through `osascript`.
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
use objc2::{AllocAnyThread, MainThreadMarker, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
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
    /// Asking failed: macOS gave an error, not the user's answer (an unsigned or ad-hoc bundle
    /// can't ask). That run's notices go through `osascript`, and macOS isn't asked again.
    Failed,
}

/// What asking came to: whether the user allowed it, or macOS's error (no answer of theirs).
pub type Asked = Result<bool, String>;

/// macOS's notification centre for this app (UserNotifications'; a stand-in in tests). Its
/// answers may come on any thread.
pub trait Center: Send + Sync {
    /// What the user said so far; asks nothing.
    fn allowed(&self, answer: Box<dyn FnOnce(Allowed) + Send>);
    /// Asks the user (alerts and sound): whether they allowed it, or why asking failed.
    fn ask(&self, answer: Box<dyn FnOnce(Asked) + Send>);
    /// Shows `notice` as Ailfred's, under its conversation's id.
    fn post(&self, notice: &Notice);
    /// Takes the notification about `conversation` out of Notification Center, if it's there.
    fn remove(&self, conversation: &str);
}

type Script = Arc<dyn Fn(&Notice) + Send + Sync>;
type Heard = Arc<dyn Fn(Allowed) + Send + Sync>;
/// Runs a job on the main thread (through the app's loop; at once in tests).
pub type Main = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// Asking macOS, as it goes this run.
#[derive(Default)]
struct Asking {
    /// macOS is asking: the notices due meanwhile, shown (or not) on its answer.
    waiting: Option<Vec<Notice>>,
    /// Asking failed this run: notices go through the script, and macOS isn't asked again.
    failed: bool,
}

/// Shows notices: through `center` (None outside an app bundle: through `script`), telling
/// `heard` what the user said each time it's learned; macOS's answers are handled on the main
/// thread (`main`).
#[derive(Clone)]
pub struct Notifier {
    center: Option<Arc<dyn Center>>,
    script: Script,
    heard: Heard,
    main: Main,
    asking: Arc<Mutex<Asking>>,
}

impl Notifier {
    pub fn new(center: Option<Arc<dyn Center>>, script: Script, heard: Heard, main: Main) -> Notifier {
        Notifier { center, script, heard, main, asking: Arc::default() }
    }

    /// This process's: UserNotifications in an app bundle, `osascript` outside one.
    pub fn for_this_process(heard: impl Fn(Allowed) + Send + Sync + 'static, main: impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static) -> Notifier {
        let center = bundled().then(|| Arc::new(Native) as Arc<dyn Center>);
        eprintln!("Ailfred: notifications through {}", if center.is_some() { "UserNotifications" } else { "osascript (not an app bundle)" });
        Notifier::new(center, Arc::new(run_script), Arc::new(heard), Arc::new(main))
    }

    /// Shows `notice`: allowed, as Ailfred's; never asked, once macOS has asked and the user
    /// allowed it; turned down, not at all; asking failed, through the script.
    pub fn notify(&self, notice: Notice) {
        let Some(center) = self.center.clone() else {
            (self.script)(&notice);
            return;
        };
        let this = self.clone();
        center.allowed(Box::new(move |allowed| match allowed {
            Allowed::Yes => {
                (this.heard)(Allowed::Yes);
                this.post(&notice);
            }
            Allowed::No => {
                eprintln!("Ailfred: notifications are off for Ailfred in System Settings; none shown");
                (this.heard)(Allowed::No);
            }
            Allowed::NotAsked | Allowed::Failed => this.ask(notice),
        }));
    }

    fn post(&self, notice: &Notice) {
        if let Some(center) = &self.center {
            center.post(notice);
        }
    }

    /// Never asked: macOS asks, one question at a time, `notice` waiting for the answer with any
    /// due meanwhile; asking failed this run, it goes through the script.
    fn ask(&self, notice: Notice) {
        let Some(center) = self.center.clone() else { return };
        {
            let mut asking = self.asking.lock().unwrap_or_else(|e| e.into_inner());
            if asking.failed {
                drop(asking);
                (self.script)(&notice);
                return;
            }
            if let Some(waiting) = &mut asking.waiting {
                waiting.push(notice);
                return;
            }
            asking.waiting = Some(vec![notice]);
        }
        let this = self.clone();
        center.ask(Box::new(move |asked| {
            let main = this.main.clone();
            main(Box::new(move || this.answered(asked)));
        }));
    }

    /// macOS's answer, on the main thread: the notices waiting show (allowed), go (turned down),
    /// or go through the script (asking failed).
    fn answered(&self, asked: Asked) {
        let waiting = {
            let mut asking = self.asking.lock().unwrap_or_else(|e| e.into_inner());
            asking.failed |= asked.is_err();
            asking.waiting.take().unwrap_or_default()
        };
        match asked {
            Ok(true) => {
                eprintln!("Ailfred: notifications allowed");
                (self.heard)(Allowed::Yes);
                waiting.iter().for_each(|notice| self.post(notice));
            }
            Ok(false) => {
                eprintln!("Ailfred: notifications turned down");
                (self.heard)(Allowed::No);
            }
            Err(error) => {
                eprintln!("Ailfred: asking for notifications failed ({error}); through osascript until Ailfred restarts");
                (self.heard)(Allowed::Failed);
                waiting.iter().for_each(|notice| (self.script)(notice));
            }
        }
    }

    /// Tells `heard` what the user said, asking nothing (Settings opening or coming to the
    /// front); nothing outside a bundle.
    pub fn check(&self) {
        if let Some(center) = &self.center {
            let heard = self.heard.clone();
            center.allowed(Box::new(move |allowed| heard(allowed)));
        }
    }

    /// `conversation` was opened in the chat: its notification, read, goes from Notification
    /// Center.
    pub fn opened(&self, conversation: &str) {
        if let Some(center) = &self.center {
            center.remove(conversation);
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
                // Authorized, and Provisional (quietly, straight into Notification Center) and
                // Ephemeral (an App Clip's) too: macOS shows them, so they count as allowed.
                _ => Allowed::Yes,
            });
        });
        UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&block);
    }

    fn ask(&self, answer: Box<dyn FnOnce(Asked) + Send>) {
        let answer = once(answer);
        let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            // SAFETY: null or a valid error for the call.
            let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
            answer(match error {
                Some(error) if !granted.as_bool() => Err(error),
                _ => Ok(granted.as_bool()),
            });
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

    fn remove(&self, conversation: &str) {
        let ids = NSArray::from_retained_slice(&[NSString::from_str(conversation)]);
        UNUserNotificationCenter::currentNotificationCenter().removeDeliveredNotificationsWithIdentifiers(&ids);
    }
}

/// What a click is handed to: the conversation it's about (None: it named none).
type OnClick = Arc<dyn Fn(Option<String>) + Send + Sync>;

/// Where clicks go: to the app's handler once it has one ([`on_click`]), and until then they
/// wait (a click that launched Ailfred comes before its host is made).
#[derive(Default)]
struct Clicks {
    to: Option<OnClick>,
    waiting: Vec<Option<String>>,
}

impl Clicks {
    /// A click about `conversation`: the handler to hand it to, or None: it waits.
    fn click(&mut self, conversation: Option<String>) -> Option<(OnClick, Option<String>)> {
        match &self.to {
            Some(to) => Some((to.clone(), conversation)),
            None => {
                self.waiting.push(conversation);
                None
            }
        }
    }

    /// From now on clicks go to `to`: it's handed back with the ones that waited.
    fn connect(&mut self, to: OnClick) -> (OnClick, Vec<Option<String>>) {
        self.to = Some(to.clone());
        (to, std::mem::take(&mut self.waiting))
    }
}

static CLICKS: Mutex<Clicks> = Mutex::new(Clicks { to: None, waiting: Vec::new() });

/// A click on one of Ailfred's notifications, about `conversation`.
fn clicked(conversation: Option<String>) {
    let to = CLICKS.lock().unwrap_or_else(|e| e.into_inner()).click(conversation);
    if let Some((to, conversation)) = to {
        to(conversation);
    }
}

/// From now on a click on one of Ailfred's notifications calls `on_click` with its conversation
/// (None: it named none), from any thread; clicks that came before (one that launched Ailfred)
/// are handed to it now. They come only once [`listen`] made Ailfred the delegate.
pub fn on_click(on_click: impl Fn(Option<String>) + Send + Sync + 'static) {
    let (to, waiting) = CLICKS.lock().unwrap_or_else(|e| e.into_inner()).connect(Arc::new(on_click));
    for conversation in waiting {
        to(conversation);
    }
}

/// Whether a response's `action` opens its conversation: a click on the notification itself
/// (the default action), not dismissing it.
fn opens(action: &NSString) -> bool {
    // SAFETY: UserNotifications' constant string.
    action == unsafe { UNNotificationDefaultActionIdentifier }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Delegate` doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "AilfredNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Shown even while Ailfred is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &UNUserNotificationCenter, _notification: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
        }

        /// Clicked: its conversation opens (dismissed: nothing does).
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            let opening = opens(&response.actionIdentifier());
            let conversation = conversation_in(&response.notification().request().content().userInfo());
            // UserNotifications hears back first, whatever the click does after.
            done.call(());
            if !opening {
                return;
            }
            // Never a panic into UserNotifications.
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("Ailfred: a notification was clicked ({conversation:?})\n").as_bytes());
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| clicked(conversation))).is_err() {
                let _ = std::io::Write::write_all(&mut std::io::stderr(), b"Ailfred: opening a clicked notification panicked\n");
            }
        }
    }
);

/// Makes Ailfred UserNotifications' delegate: a click on one of its notifications goes to
/// [`on_click`]'s handler (waiting for one), and they show while Ailfred is in front. Call it on
/// the main thread before the app finishes launching (before its run loop starts), so a click
/// that launched Ailfred reaches it too. Once, in a bundled app only (elsewhere it does nothing).
pub fn listen() {
    static ONCE: Once = Once::new();
    if MainThreadMarker::new().is_none() || !bundled() {
        return;
    }
    ONCE.call_once(|| {
        let delegate: Retained<Delegate> = {
            let this = Delegate::alloc().set_ivars(());
            // SAFETY: NSObject's plain initializer.
            unsafe { msg_send![super(this), init] }
        };
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The centre holds its delegate weakly: this one is kept for the app's life.
        let _kept_for_the_apps_life = Retained::into_raw(delegate);
    });
}
