//! The Settings window: the capture's and the quick input's shortcuts (rune-kit's recorders,
//! with what happened to a saved one that was taken at startup), the save folder, the model
//! (Claude's version and the Anthropic API key, which lives in the Keychain), whether Screen
//! Recording is on (with the way to System Settings), whether the model may control the Mac (and
//! then whether Accessibility is on), whether it may use the connected apps (and whether pi is
//! signed in to Composio), whether apps on this Mac may reach the conversation (the local
//! server), whether Ailfred remembers what the user tells it (with the memory page:
//! `settings_ui/memory.rs`), and whether animations play under the system's Reduce Motion.

use std::path::PathBuf;
use std::sync::OnceLock;

use rune::{AppHandle, Cx, El, FileDialogOptions, Shortcut, ShortcutError, TextEdit, Tx, col, row, text};
use rune_kit::{Button, Checkbox, Kit, SegmentedControl, ShortcutRecorder, ShortcutRecorderState, TextInput};

use crate::Host;
use crate::keychain;
use crate::model;
use crate::settings::{HotKey, Settings, ShortcutFor};

mod memory;
mod routines;

/// The window's size in points.
pub const SIZE: (f32, f32) = (860.0, 700.0);
/// Its two columns' width, and the gap between them, inside its 24-point padding.
const COLUMN_GAP: f32 = 28.0;
const COLUMN: f32 = (SIZE.0 - 48.0 - COLUMN_GAP) / 2.0;

pub const COMPUTER_CONTROL_LABEL: &str = "Let the model control this Mac";
pub const LOCAL_SERVER_LABEL: &str = "Local server";
pub const CONNECTED_APPS_LABEL: &str = "Connected apps";

pub struct SettingsUi {
    settings: Settings,
    /// The capture's shortcut, and the quick input's.
    recorder: ShortcutRecorderState,
    quick_recorder: ShortcutRecorderState,
    /// What happened to each saved shortcut at startup, when it was taken.
    capture_notice: Option<String>,
    quick_notice: Option<String>,
    folder: PathBuf,
    ignore_reduce_motion: bool,
    /// The model picked (its id), and the API key being typed (a secure field).
    model: String,
    key: TextEdit,
    /// Where replies come from; empty until Settings opens (`refresh_status`): asking costs a
    /// Keychain call, which waits for the user to look.
    status: String,
    /// None only in the placeholder `init` Rune requires; the real state is supplied.
    host: Option<AppHandle<Host>>,
    capture: HotKey,
    quick: HotKey,
    error: Option<String>,
    /// Whether Screen Recording is on, as last checked (None: not yet).
    screen_recording: Option<bool>,
    /// How it's checked (the system's; a fake in tests).
    check_screen_recording: fn() -> bool,
    /// Settings' computer-control switch, and whether Accessibility is on as last checked (only
    /// while the switch is on: nothing else needs it).
    computer_control: bool,
    accessibility: Option<bool>,
    check_accessibility: fn() -> bool,
    /// Settings' local-server switch.
    local_server: bool,
    /// Settings' connected-apps switch, whether pi is signed in to Composio as last checked
    /// (only while the switch is on), how that's checked, and whether a sign-in is going on.
    connected_apps: bool,
    signed_in: Option<bool>,
    check_signed_in: fn() -> bool,
    signing_in: bool,
    /// Why the connected apps couldn't be set up, last time they were switched on.
    connections_error: Option<String>,
    /// The routines (the host's and the timer's too), and the one in the editor, if open.
    routines: crate::routines::Shared,
    editing: Option<routines::Editor>,
    /// Now, in Unix seconds, for their next and last runs.
    clock: fn() -> i64,
    /// The routines Run now asked for.
    #[cfg(test)]
    ran: Vec<String>,
    /// Settings' memory switch, and the memory page.
    memory_on: bool,
    memory: memory::Pane,
}

/// The user's memory folder (`docs/memory.md`).
fn memory_dir() -> PathBuf {
    ailfred_core::memory::dir(&crate::history::app_dir_now())
}

fn now() -> i64 {
    crate::history::now_secs() as i64
}

/// Whether Ailfred's pi has Composio's tokens (names in a file only: cheap, nothing asked).
fn composio_signed_in() -> bool {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    crate::pi_setup::connections::signed_in(&crate::pi_data(&home))
}

/// Where replies come from with pi picked.
fn pi_status() -> String {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match crate::pi_setup::pi_binary(&home) {
        Some(_) => "Replies come from pi, on your pi setup's model and sign-ins".into(),
        None => "pi isn't installed: install it, or set AILFRED_PI".into(),
    }
}

impl SettingsUi {
    pub fn new(settings: Settings, host: AppHandle<Host>, capture: HotKey, quick: HotKey, routines: crate::routines::Shared) -> SettingsUi {
        let recorder = ShortcutRecorderState::new(settings.shortcut());
        let quick_recorder = ShortcutRecorderState::new(settings.quick_shortcut());
        let folder = settings.folder();
        let ignore_reduce_motion = settings.ignore_reduce_motion();
        let model = settings.model();
        let computer_control = settings.computer_control();
        let local_server = settings.local_server();
        let connected_apps = settings.connected_apps(|| false);
        SettingsUi {
            memory_on: settings.memory(),
            memory: memory::Pane::new(memory_dir()),
            routines,
            editing: None,
            clock: now,
            #[cfg(test)]
            ran: Vec::new(),
            computer_control,
            local_server,
            connected_apps,
            signed_in: None,
            check_signed_in: composio_signed_in,
            signing_in: false,
            connections_error: None,
            accessibility: None,
            check_accessibility: crate::app_env::accessibility_allowed_quiet,
            settings,
            recorder,
            quick_recorder,
            capture_notice: None,
            quick_notice: None,
            folder,
            ignore_reduce_motion,
            model,
            key: TextEdit::new(""),
            status: String::new(),
            host: Some(host),
            capture,
            quick,
            error: None,
            screen_recording: None,
            check_screen_recording: crate::app_env::screen_recording_allowed_quiet,
        }
    }

    /// Settings opened: says where replies come from now, and whether Screen Recording is on.
    pub fn refresh_status(&mut self) {
        self.status = if self.model == model::PI { pi_status() } else { model::status_now() };
        self.check_permissions();
    }

    /// Asks whether Screen Recording is on (cheap, no prompt); a change shows in the menu too.
    fn check_permissions(&mut self) {
        self.accessibility = self.computer_control.then(|| (self.check_accessibility)());
        self.signed_in = self.connected_apps.then(|| (self.check_signed_in)());
        let allowed = (self.check_screen_recording)();
        if self.screen_recording.replace(allowed) == Some(allowed) {
            return;
        }
        if let Some(host) = &self.host {
            host.update(move |host, _| host.set_permission(allowed));
        }
    }

    /// A model picked in the chat's composer: kept, and shown here. The status line is looked
    /// up again only if Settings showed it (it asks the Keychain).
    pub fn choose_model(&mut self, id: &str) {
        if !model::MODELS.iter().any(|(m, _)| *m == id) {
            return;
        }
        self.settings.set_model(id);
        self.model = self.settings.model();
        if !self.status.is_empty() {
            self.refresh_status();
        }
    }

    /// A model's segment clicked: it's kept, and the status says where replies come from.
    fn pick_model(&mut self, index: usize) {
        let Some((id, _)) = model::MODELS.get(index) else { return };
        self.settings.set_model(id);
        self.model = self.settings.model();
        self.refresh_status();
    }

    /// Save: the typed key goes to the Keychain and the field empties.
    fn save_key(&mut self) {
        let key = self.key.text.trim().to_owned();
        if key.is_empty() {
            self.error = Some("Paste your Anthropic API key first.".into());
            return;
        }
        match keychain::set(&key) {
            Ok(()) => {
                self.key.clear();
                self.error = None;
                self.refresh_status();
            }
            Err(e) => self.error = Some(format!("Couldn't save the key in the Keychain: {e}.")),
        }
    }

    /// Remove: forgets the key in the Keychain.
    fn remove_key(&mut self) {
        match keychain::remove() {
            Ok(()) => {
                self.error = None;
                self.refresh_status();
            }
            Err(e) => self.error = Some(format!("Couldn't remove the key from the Keychain: {e}.")),
        }
    }

    /// A saved shortcut was taken at startup: `active` is the one that works instead (its
    /// default), if any; else the saved one stays shown, and recording it again retries it.
    pub fn shortcut_notice(&mut self, which: ShortcutFor, active: Option<Shortcut>, notice: String) {
        let (recorder, slot) = match which {
            ShortcutFor::Capture => (&mut self.recorder, &mut self.capture_notice),
            ShortcutFor::QuickInput => (&mut self.quick_recorder, &mut self.quick_notice),
        };
        if let Some(active) = active {
            *recorder = ShortcutRecorderState::new(Some(active));
        }
        // Recording the chord shown keeps it (saved, the notice gone), even the one that works.
        recorder.mark_unregistered();
        *slot = Some(notice);
    }

    /// The computer-control switch: kept, handed to the app (which serves the tools or stops),
    /// and, turned on, Accessibility is looked at.
    fn toggle_computer_control(&mut self) {
        self.computer_control = !self.computer_control;
        self.settings.set_computer_control(self.computer_control);
        self.check_permissions();
        let on = self.computer_control;
        if let Some(host) = &self.host {
            host.update(move |host, _| host.set_computer_control(on));
        }
    }

    /// Computer control was switched on but couldn't start (its port, say): the switch shows
    /// off again, is kept off, and the error says why.
    pub fn computer_control_failed(&mut self, reason: String) {
        self.computer_control = false;
        self.settings.set_computer_control(false);
        self.accessibility = None;
        self.error = Some(format!("Computer control couldn't start: {reason}. Turn it on to try again."));
    }

    /// The local-server switch: kept, and handed to the app, which starts or stops the server.
    fn toggle_local_server(&mut self) {
        self.local_server = !self.local_server;
        self.settings.set_local_server(self.local_server);
        let on = self.local_server;
        if let Some(host) = &self.host {
            host.update(move |host, _| host.set_local_server(on));
        }
    }

    /// The connected-apps switch: kept, and handed to the app, which puts Composio's server in
    /// pi's setup or takes it out (pi starts again for the next message); turned on, the
    /// sign-in is looked at.
    fn toggle_connected_apps(&mut self) {
        self.connected_apps = !self.connected_apps;
        self.connections_error = None;
        self.settings.set_connected_apps(self.connected_apps);
        self.check_permissions();
        let on = self.connected_apps;
        if let Some(host) = &self.host {
            host.update(move |host, _| host.set_connected_apps(on));
        }
    }

    /// The connected apps couldn't be set up (their guard couldn't be written, say): the switch
    /// shows off again, is kept off, and their line says why.
    pub fn connected_apps_failed(&mut self, reason: String) {
        self.connected_apps = false;
        self.settings.set_connected_apps(false);
        self.signed_in = None;
        self.connections_error = Some(reason);
    }

    /// Sign in…: the app runs pi's sign-in, which opens the browser; [`Self::signed_in`] comes
    /// back once it's over.
    fn sign_in(&mut self) {
        if self.signing_in {
            return;
        }
        self.signing_in = true;
        self.error = None;
        if let Some(host) = &self.host {
            host.update(|host, _| host.sign_in_to_connected_apps());
        }
    }

    /// pi's sign-in to Composio is over: done, or why not (with the command to run by hand).
    pub fn signed_in(&mut self, result: Result<(), String>) {
        self.signing_in = false;
        self.error = result.err().map(|why| {
            let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            let pi = crate::pi_setup::pi_binary(&home);
            let by_hand = crate::pi_setup::connections::sign_in_by_hand(pi.as_deref(), &crate::pi_data(&home), &home);
            format!("Signing in to Composio didn't finish: {why}. Try again, or run this in Terminal: {by_hand}")
        });
        self.check_permissions();
    }

    /// A routine ran, or started: its lines show it (the next frame reads them again).
    pub fn routines_changed(&mut self) {}

    fn toggle_reduce_motion(&mut self) {
        self.ignore_reduce_motion = !self.ignore_reduce_motion;
        self.settings.set_ignore_reduce_motion(self.ignore_reduce_motion);
    }

    /// The window is built with its state supplied (`WindowSpec::state`); `AppSpec` still wants an
    /// `init`, which gets a detached copy that changes nothing.
    pub fn placeholder() -> SettingsUi {
        let settings = Settings::with(rune::prefs::Prefs::memory());
        let recorder = ShortcutRecorderState::new(settings.shortcut());
        let quick_recorder = ShortcutRecorderState::new(settings.quick_shortcut());
        SettingsUi {
            memory_on: settings.memory(),
            memory: memory::Pane::new(memory_dir()),
            routines: crate::routines::Shared::memory(ailfred_core::routine::Routines::seeded()),
            editing: None,
            clock: now,
            #[cfg(test)]
            ran: Vec::new(),
            computer_control: settings.computer_control(),
            local_server: settings.local_server(),
            connected_apps: settings.connected_apps(|| false),
            signed_in: None,
            check_signed_in: composio_signed_in,
            signing_in: false,
            connections_error: None,
            accessibility: None,
            check_accessibility: crate::app_env::accessibility_allowed_quiet,
            quick_recorder,
            capture_notice: None,
            quick_notice: None,
            quick: HotKey::quick_input(),
            folder: settings.folder(),
            ignore_reduce_motion: settings.ignore_reduce_motion(),
            model: settings.model(),
            key: TextEdit::new(""),
            status: String::new(),
            settings,
            recorder,
            host: None,
            capture: HotKey::capture(),
            error: None,
            screen_recording: None,
            check_screen_recording: crate::app_env::screen_recording_allowed_quiet,
        }
    }
}

fn kit(dark: bool) -> &'static Kit {
    static DARK: OnceLock<Kit> = OnceLock::new();
    static LIGHT: OnceLock<Kit> = OnceLock::new();
    if dark { DARK.get_or_init(|| Kit::neutral(true)) } else { LIGHT.get_or_init(|| Kit::neutral(false)) }
}

pub fn view(s: &SettingsUi, cx: &mut Cx<SettingsUi>) -> El {
    crate::settings::apply_motion(cx);
    let k = kit(cx.system_dark());
    let label = |t: &str| text(t).font(k.ty.ui_medium).color(k.c.text_strong);
    let notice = |key: &str, notice: &Option<String>| notice.as_ref().map(|n| text(n.clone()).key(key).wrap().font(k.ty.small).color(k.c.text_weak));
    let mut shortcuts = col()
        .gap(8.0)
        .child(label("Shortcuts"))
        .child(ShortcutRecorder::new("capture-shortcut", &s.recorder, |s: &mut SettingsUi| &mut s.recorder).label("Capture area").on_change(change_shortcut).build(k));
    if let Some(n) = notice("capture-notice", &s.capture_notice) {
        shortcuts = shortcuts.child(n);
    }
    shortcuts = shortcuts.child(
        ShortcutRecorder::new("quick-shortcut", &s.quick_recorder, |s: &mut SettingsUi| &mut s.quick_recorder)
            .label("Quick input")
            .on_change(change_quick_shortcut)
            .build(k),
    );
    if let Some(n) = notice("quick-notice", &s.quick_notice) {
        shortcuts = shortcuts.child(n);
    }
    let folder = row()
        .gap(10.0)
        .child(text(short(&s.folder)).font(k.ty.ui).color(k.c.text_weak))
        .child(Button::new("Choose…").on_press_tx(choose_folder).build(k));
    let labels: Vec<&str> = model::MODELS.iter().map(|(_, label)| *label).collect();
    let selected = model::MODELS.iter().position(|(id, _)| *id == s.model);
    let models = SegmentedControl::new(&labels, selected).label("Model").on_pick(|s: &mut SettingsUi, i, _| s.pick_model(i)).build(k);
    let key = TextInput::new(&s.key)
        .secure()
        .placeholder("sk-ant-…")
        .label("Anthropic API key")
        .on_edit(|s: &mut SettingsUi| &mut s.key)
        .on_submit(|s: &mut SettingsUi, _| s.save_key())
        .build(k);
    let key_row = row()
        .gap(8.0)
        .items_center()
        .child(key)
        .child(Button::new("Save").on_press(|s: &mut SettingsUi| s.save_key()).build(k))
        .child(Button::new("Remove").on_press(|s: &mut SettingsUi| s.remove_key()).build(k));
    let mut model_section = col().key("model-section").gap(8.0).child(label("Model")).child(models).child(col().key("api-key").gap(8.0).child(key_row));
    if !s.status.is_empty() {
        model_section = model_section.child(text(s.status.clone()).key("status").font(k.ty.small).color(k.c.text_weak));
    }
    // Two columns, so it fits a 900-point screen: what the user sets up (shortcuts, folder,
    // model, memory, routines), and what the Mac and the model may do.
    let left = col()
        .key("left")
        .w(COLUMN)
        .gap(18.0)
        .child(shortcuts)
        .child(col().gap(8.0).child(label("Save screenshots to")).child(folder))
        .child(model_section)
        .child(memory::switch(s, k))
        .child(routines::section(s, k, label("Routines")));
    let mut right = col().key("right").w(COLUMN).gap(18.0);
    if let Some(allowed) = s.screen_recording {
        right = right.child(permissions(allowed, s.accessibility, k, label("Permissions")));
    }
    right = right
        .child(switch(
            Checkbox::new(s.computer_control).label(COMPUTER_CONTROL_LABEL).on_toggle(|s: &mut SettingsUi| s.toggle_computer_control()),
            "With pi or Claude Code, the model can see the screen, click and type. Each 30-minute session asks you first, and so does every action that sends, pays, buys or deletes.",
            k,
        ))
        .child(connected_apps(s, k))
        .child(switch(
            Checkbox::new(s.local_server).label(LOCAL_SERVER_LABEL).on_toggle(|s: &mut SettingsUi| s.toggle_local_server()),
            "Lets apps on this Mac show and continue your conversation. They need the key Ailfred writes for them.",
            k,
        ))
        .child(switch(
            Checkbox::new(s.ignore_reduce_motion).label("Show animations even with Reduce Motion on").on_toggle(|s: &mut SettingsUi| s.toggle_reduce_motion()),
            "Ignores Reduce Motion in System Settings › Accessibility › Display.",
            k,
        ));
    let mut page = col()
        .w_full()
        .h_full()
        .padding(24.0)
        .gap(18.0)
        .fill(k.c.page)
        // Back from System Settings: Screen Recording may have changed.
        .on_window_focus(|s: &mut SettingsUi, focused, _| {
            if focused {
                s.check_permissions();
                // Back from editing the memory in Finder's folder: as it is now.
                if s.memory.open {
                    s.memory.read();
                }
            }
        })
        .child(match &s.editing {
            // The routine editor takes the window while it's open.
            Some(editor) => routines::editor(s, editor, k),
            // So does the memory page.
            None if s.memory.open => memory::page(s, k),
            None => row().w_full().items_start().gap(COLUMN_GAP).child(left).child(right),
        });
    if let Some(error) = &s.error {
        page = page.child(text(error.clone()).wrap().font(k.ty.small).color(k.c.text_weak));
    }
    page.child(text(version_line(option_env!("AILFRED_BUILD"))).key("version").font(k.ty.small).color(k.c.text_weak))
}

/// "Ailfred 0.1.0 (build 119)": the version and the build number scripts/bundle-mac stamps in
/// (`AILFRED_BUILD`, the same as the bundle's CFBundleVersion); a plain `cargo build` has none.
fn version_line(build: Option<&str>) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match build.filter(|b| !b.is_empty()) {
        Some(build) => format!("Ailfred {version} (build {build})"),
        None => format!("Ailfred {version} (development build)"),
    }
}

/// Screen Recording, on or off; off, the way to turn it on. Then Accessibility the same way, when
/// computer control needs it (`Some`).
fn permissions(allowed: bool, accessibility: Option<bool>, k: &Kit, title: El) -> El {
    let line = if allowed {
        "Screen Recording: On, so Ailfred can capture the screen."
    } else {
        "Screen Recording: Off. Turn on Ailfred there, then quit and reopen it."
    };
    let mut section = col().key("permissions").gap(8.0).child(title).child(text(line).key("screen-recording").wrap().font(k.ty.ui).color(k.c.text_weak));
    if !allowed {
        let open = Button::new("Open System Settings…").on_press(|_: &mut SettingsUi| crate::open(crate::app_env::SCREEN_RECORDING_SETTINGS)).build(k);
        section = section.child(row().child(open));
    }
    if let Some(on) = accessibility {
        let line = if on {
            "Accessibility: On, so the model can click and type."
        } else {
            "Accessibility: Off. Computer control needs it to click and type: turn on Ailfred there."
        };
        section = section.child(text(line).key("accessibility").wrap().font(k.ty.ui).color(k.c.text_weak));
        if !on {
            // macOS's prompt lists Ailfred in the pane, so there's only its switch to flip.
            let open = Button::new("Open Accessibility Settings…")
                .on_press(|_: &mut SettingsUi| {
                    crate::computer::request_accessibility();
                    crate::open(crate::app_env::ACCESSIBILITY_SETTINGS);
                })
                .build(k);
            section = section.child(row().child(open));
        }
    }
    section
}

/// A switch, `checkbox` (its label and action set) with `description` wrapped under its label to
/// the column's width (the kit's own description stays on one line).
fn switch(checkbox: Checkbox, description: &str, k: &Kit) -> El {
    col()
        .gap(2.0)
        .child(checkbox.build(k))
        .child(text(description.to_owned()).key("description").wrap().font(k.ty.text_xsmall.lh(15.6)).color(k.c.std_text).pl(28.0))
}

/// The connected-apps switch; on, whether pi is signed in to Composio, with Sign in… when not.
fn connected_apps(s: &SettingsUi, k: &Kit) -> El {
    let switch = switch(
        Checkbox::new(s.connected_apps).label(CONNECTED_APPS_LABEL).on_toggle(|s: &mut SettingsUi| s.toggle_connected_apps()),
        "With pi, your apps in Composio: Gmail, Calendar, GitHub, Jira, Slack. Once the conversation has read them, or the screen, anything but a read asks you first, pi's commands and file edits included.",
        k,
    );
    let mut section = col().gap(8.0).child(switch);
    let failed = s.connections_error.as_ref().map(|why| format!("Connected apps couldn't be set up: {why}. Turn them on to try again."));
    let line = match (s.connected_apps, s.signing_in, s.signed_in) {
        (false, ..) => failed,
        (true, false, None) => None,
        (true, true, _) => Some("Composio: signing in. Finish in your browser.".to_owned()),
        (true, false, Some(true)) => Some("Composio: Signed in.".to_owned()),
        (true, false, Some(false)) => Some("Composio: Not signed in.".to_owned()),
    };
    if let Some(line) = line {
        let mut status = row().gap(10.0).items_center().child(text(line).key("connections").wrap().font(k.ty.small).color(k.c.text_weak).grow(1.0));
        if !s.signing_in && s.signed_in == Some(false) {
            status = status.child(Button::new("Sign in…").on_press(|s: &mut SettingsUi| s.sign_in()).build(k));
        }
        section = section.child(status);
    }
    section
}

/// `~/Desktop` rather than `/Users/name/Desktop`.
fn short(path: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let full = path.to_string_lossy();
    match full.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => full.into_owned(),
    }
}

/// The recorder's proposal: register it (refusing keeps the old one), then save it and show it in
/// the menu.
fn change_shortcut(s: &mut SettingsUi, shortcut: Option<&Shortcut>, _: &mut Tx) -> Result<(), ShortcutError> {
    let Some(host) = s.host.clone() else { return Ok(()) };
    s.capture.replace(&host, shortcut)?;
    s.settings.set_shortcut(shortcut);
    s.capture_notice = None;
    let shown = shortcut.cloned();
    host.update(move |host, _| host.show_shortcut(ShortcutFor::Capture, shown.as_ref()));
    Ok(())
}

/// The same for the quick input's shortcut.
fn change_quick_shortcut(s: &mut SettingsUi, shortcut: Option<&Shortcut>, _: &mut Tx) -> Result<(), ShortcutError> {
    let Some(host) = s.host.clone() else { return Ok(()) };
    s.quick.replace(&host, shortcut)?;
    s.settings.set_quick_shortcut(shortcut);
    s.quick_notice = None;
    let shown = shortcut.cloned();
    host.update(move |host, _| host.show_shortcut(ShortcutFor::QuickInput, shown.as_ref()));
    Ok(())
}

fn choose_folder(s: &mut SettingsUi, tx: &mut Tx) {
    let options = FileDialogOptions { title: "Save screenshots to".into(), directory: Some(s.folder.clone()), ..Default::default() };
    tx.open_folder(options, |s: &mut SettingsUi, answer, _| match answer {
        Ok(Some(folder)) => {
            s.settings.set_folder(&folder);
            s.folder = folder;
            s.error = None;
        }
        Ok(None) => {}
        Err(e) => s.error = Some(format!("Couldn't open the folder picker: {e}")),
    });
}

#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use super::*;
    use crate::settings::{MODEL_TEST, ShortcutFor};

    fn ui() -> SettingsUi {
        SettingsUi::placeholder()
    }

    #[test]
    fn picking_a_model_selects_it_and_keeps_it_for_the_next_message() {
        let _turn = MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = ui();
        assert_eq!(s.model, "claude-sonnet-5-5");
        s.pick_model(1);
        assert_eq!((s.model.as_str(), s.settings.model().as_str()), ("claude-opus-5-5", "claude-opus-5-5"));
        assert_eq!(crate::settings::model_now(), "claude-opus-5-5");
        s.pick_model(7);
        assert_eq!(s.model, "claude-opus-5-5", "no such segment");
        s.pick_model(0);
        assert_eq!(crate::settings::model_now(), "claude-sonnet-5-5");
    }

    #[test]
    fn picking_pi_says_replies_come_from_it_and_claude_says_its_own() {
        let _turn = MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = ui();
        s.pick_model(2);
        assert_eq!(s.model, "pi");
        assert!(s.status.contains("pi"), "{}", s.status);
        s.pick_model(0);
        assert_eq!(s.status, model::status_now());
    }

    #[test]
    fn a_model_chosen_in_the_chat_is_kept_and_shown_here() {
        let _turn = MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = ui();
        s.choose_model("claude-opus-5-5");
        assert_eq!((s.model.as_str(), s.settings.model().as_str()), ("claude-opus-5-5", "claude-opus-5-5"));
        s.choose_model("nope");
        assert_eq!(s.model, "claude-opus-5-5");
        assert!(s.status.is_empty(), "Settings not opened: no Keychain lookup");
        s.choose_model(crate::model::DEFAULT_MODEL);
        assert_eq!(crate::settings::model_now(), crate::model::DEFAULT_MODEL);
    }

    // The Keychain here is the test build's, in memory: no test touches the real one.
    #[test]
    fn saving_a_key_keeps_it_in_the_keychain_and_empties_the_field_and_removing_forgets_it() {
        // The Keychain changes where replies come from, which other tests read.
        let _turn = MODEL_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = ui();
        s.key = TextEdit::new("  sk-ant-abc \n");
        s.save_key();
        assert_eq!(keychain::get().as_deref(), Some("sk-ant-abc"), "trimmed");
        assert_eq!(s.key.text, "", "the key doesn't stay on screen");
        assert_eq!(s.status, "Replies come from the Anthropic API (key in Keychain)");
        assert!(s.error.is_none());
        s.remove_key();
        assert_eq!(keychain::get(), None);
        assert!(!s.status.contains("Keychain"), "{}", s.status);
        assert!(!s.status.is_empty());
    }

    #[test]
    fn saving_nothing_says_so_and_leaves_the_keychain_alone() {
        let mut s = ui();
        s.key = TextEdit::new("   ");
        s.save_key();
        assert_eq!(s.error.as_deref(), Some("Paste your Anthropic API key first."));
    }

    fn frames(s: SettingsUi) -> Runtime<SettingsUi> {
        let mut rt = Runtime::new(s, view, SIZE, Env::new(true, 2.0));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn shown(rt: &Runtime<SettingsUi>) -> Vec<rune::ElementInfo> {
        rt.elements().into_iter().filter(|e| !e.exiting).collect()
    }

    /// Everything drawn lies inside the window, clear of its padding on the right.
    fn inside(rt: &Runtime<SettingsUi>) {
        for e in shown(rt).into_iter().filter(|e| e.rect[2] < SIZE.0 - 1.0) {
            let right = e.rect[0] + e.rect[2];
            assert!(right <= SIZE.0 - 24.0 + 0.5, "{:?} {:?} ends at x {right}", e.key, e.text.as_deref().or(e.label.as_deref()));
        }
    }

    #[test]
    fn computer_control_is_off_and_turning_it_on_keeps_it_and_shows_accessibility() {
        let mut s = ui();
        s.check_accessibility = || false;
        s.refresh_status();
        let rt = frames(s);
        let els = shown(&rt);
        let switch = els.iter().find(|e| e.role == "checkbox" && e.label.as_deref() == Some(COMPUTER_CONTROL_LABEL));
        assert!(switch.is_some(), "the switch is there");
        assert!(!els.iter().any(|e| e.key.as_deref() == Some("accessibility")), "not needed while it's off");
        let mut s = ui();
        s.check_accessibility = || false;
        s.refresh_status();
        s.toggle_computer_control();
        assert!(s.computer_control && s.settings.computer_control(), "on, and kept");
        let rt = frames(s);
        let els = shown(&rt);
        let says = els.iter().find(|e| e.key.as_deref() == Some("accessibility")).and_then(|e| e.text.clone()).unwrap_or_default();
        assert!(says.contains("Accessibility: Off"), "{says:?}");
        assert!(els.iter().any(|e| e.role == "button" && e.label.as_deref() == Some("Open Accessibility Settings…")));
    }

    #[test]
    fn computer_control_that_couldnt_start_shows_the_switch_off_again_and_says_why() {
        let mut s = ui();
        s.check_accessibility = || false;
        s.toggle_computer_control();
        s.computer_control_failed("Address already in use".into());
        assert!(!s.computer_control && !s.settings.computer_control(), "off again, and kept off");
        assert_eq!(s.accessibility, None, "not needed while it's off");
        let rt = frames(s);
        let els = shown(&rt);
        assert!(els.iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("Computer control couldn't start") && t.contains("Address already in use"))));
    }

    #[test]
    fn the_local_server_switch_is_off_and_turning_it_on_keeps_it() {
        let rt = frames(ui());
        let switch = shown(&rt).into_iter().find(|e| e.role == "checkbox" && e.label.as_deref() == Some(LOCAL_SERVER_LABEL));
        assert!(switch.is_some(), "the switch is there");
        let mut s = ui();
        assert!(!s.local_server, "off by default");
        s.toggle_local_server();
        assert!(s.local_server && s.settings.local_server(), "on, and kept");
        s.toggle_local_server();
        assert!(!s.local_server && !s.settings.local_server(), "off again");
    }

    #[test]
    fn connected_apps_are_off_and_turned_on_say_whether_pi_is_signed_in_to_composio_with_a_way_to_sign_in() {
        let says = |rt: &Runtime<SettingsUi>| shown(rt).iter().find(|e| e.key.as_deref() == Some("connections")).and_then(|e| e.text.clone());
        let sign_in_button = |rt: &Runtime<SettingsUi>| shown(rt).iter().any(|e| e.role == "button" && e.label.as_deref() == Some("Sign in…"));
        let mut s = ui();
        s.check_signed_in = || false;
        s.refresh_status();
        let rt = frames(s);
        assert!(shown(&rt).iter().any(|e| e.role == "checkbox" && e.label.as_deref() == Some(CONNECTED_APPS_LABEL)), "the switch is there");
        assert_eq!(says(&rt), None, "off: nothing to say");
        assert!(!sign_in_button(&rt));

        let mut s = ui();
        assert!(!s.connected_apps, "off by default");
        s.check_signed_in = || false;
        s.refresh_status();
        s.toggle_connected_apps();
        assert!(s.connected_apps && s.settings.connected_apps(|| false), "on, and kept");
        let mut rt = frames(s);
        assert!(says(&rt).is_some_and(|t| t.contains("Not signed in")), "{:?}", says(&rt));
        assert!(sign_in_button(&rt), "a way to sign in");

        rt.update(|s, _| s.sign_in());
        rt.frame(1.0 / 60.0);
        assert!(says(&rt).is_some_and(|t| t.contains("browser")), "{:?}", says(&rt));
        assert!(!sign_in_button(&rt), "once at a time");
        rt.update(|s, _| s.signed_in(Err("timed out".into())));
        rt.frame(1.0 / 60.0);
        let error = shown(&rt).iter().filter_map(|e| e.text.clone()).find(|t| t.contains("timed out"));
        assert!(error.is_some_and(|t| t.contains("pi mcp login composio")), "why, and the command to run by hand");
        assert!(sign_in_button(&rt), "try again");

        rt.update(|s, _| {
            s.check_signed_in = || true;
            s.signed_in(Ok(()));
        });
        rt.frame(1.0 / 60.0);
        assert!(says(&rt).is_some_and(|t| t.contains("Signed in")), "{:?}", says(&rt));
        assert!(!sign_in_button(&rt));
        rt.update(|s, _| {
            assert!(s.error.is_none(), "the old error goes");
            s.toggle_connected_apps();
            assert!(!s.connected_apps && !s.settings.connected_apps(|| true), "off again, and kept off");
        });
    }

    #[test]
    fn connected_apps_that_couldnt_be_set_up_show_the_switch_off_and_say_why_in_their_line() {
        let says = |rt: &Runtime<SettingsUi>| shown(rt).iter().find(|e| e.key.as_deref() == Some("connections")).and_then(|e| e.text.clone());
        let mut s = ui();
        s.check_signed_in = || true;
        s.toggle_connected_apps();
        s.connected_apps_failed("the connected apps' guard couldn't be written to x (Is a directory)".into());
        assert!(!s.connected_apps && !s.settings.connected_apps(|| true), "off again, and kept off");
        let mut rt = frames(s);
        let line = says(&rt);
        assert!(line.as_ref().is_some_and(|t| t.contains("couldn't be set up") && t.contains("guard couldn't be written")), "{line:?}");
        rt.update(|s, _| s.toggle_connected_apps());
        rt.frame(1.0 / 60.0);
        assert!(says(&rt).is_some_and(|t| t.contains("Signed in")), "turned on again, the old error goes: {:?}", says(&rt));
    }

    #[test]
    fn the_worst_case_fits_screen_recording_off_and_both_shortcuts_taken() {
        let mut s = ui();
        s.check_screen_recording = || false;
        s.check_accessibility = || false;
        s.check_signed_in = || false;
        s.refresh_status();
        s.toggle_computer_control();
        s.toggle_connected_apps();
        let taken = |s: &str| -> Shortcut { s.parse().unwrap() };
        let started = crate::settings::start_shortcuts(
            &[(Some(taken("ctrl+alt+shift+cmd+j")), crate::settings::DEFAULT_SHORTCUT), (Some(taken("ctrl+alt+shift+cmd+k")), crate::settings::DEFAULT_QUICK_SHORTCUT)],
            |_, s| if s.is_some_and(|s| s.to_string().contains('j') || s.to_string().contains('k')) { Err(rune::ShortcutError::Conflict) } else { Ok(()) },
        );
        for (which, started) in [ShortcutFor::Capture, ShortcutFor::QuickInput].into_iter().zip(started) {
            s.shortcut_notice(which, started.active, started.notice.expect("taken"));
        }
        s.error = Some("Couldn't save the key in the Keychain: The user name or passphrase you entered is not correct.".into());
        let rt = frames(s);
        inside(&rt);
        assert!(shown(&rt).iter().any(|e| e.key.as_deref() == Some("version")), "the version is shown, at the bottom");
        let low = shown(&rt).iter().filter(|e| e.key.is_some() || !e.role.is_empty()).filter(|e| e.rect[3] < SIZE.1 - 1.0).map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 <= SIZE.1, "the lowest ends at {low}");
    }

    // Routines.

    use ailfred_core::routine::{BRIEF_ID, LastRun, MAX, Outcome};

    fn routines_ui(connected: bool) -> SettingsUi {
        let mut s = ui();
        s.connected_apps = connected;
        s.clock = || 1_795_000_000;
        s
    }

    fn text_of(rt: &Runtime<SettingsUi>, key: &str) -> Option<String> {
        shown(rt).into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text)
    }

    fn button(rt: &Runtime<SettingsUi>, label: &str) -> bool {
        shown(rt).iter().any(|e| e.role == "button" && e.label.as_deref() == Some(label))
    }

    #[test]
    fn the_routines_section_lists_the_brief_off_with_its_schedule_edit_and_run_now() {
        let rt = frames(routines_ui(true));
        let els = shown(&rt);
        assert!(els.iter().any(|e| e.role == "checkbox" && e.label.as_deref() == Some("Morning brief")), "its switch");
        assert!(els.iter().any(|e| e.text.as_deref() == Some("Weekdays 08:30")));
        assert!(button(&rt, "Edit…") && button(&rt, "Run now") && button(&rt, "New routine"));
        assert_eq!(text_of(&rt, "routine-runs-morning-brief").as_deref(), Some("Off"));
        assert_eq!(text_of(&rt, "routines-off"), None, "the connected apps are on");
        inside(&rt);
    }

    #[test]
    fn routines_whose_file_cant_be_read_say_so_in_their_section() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ailfred-settings-routines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(crate::routines::FILE);
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut s = routines_ui(true);
        s.routines = crate::routines::Shared::open(path.clone());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let rt = frames(s);
        assert!(text_of(&rt, "routines-problem").is_some_and(|t| t.contains("couldn't be read")), "{:?}", text_of(&rt, "routines-problem"));
        assert_eq!(text_of(&frames(routines_ui(true)), "routines-problem"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_connected_apps_off_the_section_says_routines_dont_run_and_run_now_does_nothing() {
        let mut rt = frames(routines_ui(false));
        assert!(text_of(&rt, "routines-off").is_some_and(|t| t.contains("Connected apps")), "{:?}", text_of(&rt, "routines-off"));
        rt.update(|s, _| {
            s.run_routine_now(BRIEF_ID);
            assert!(s.ran.is_empty());
        });
    }

    #[test]
    fn turning_the_brief_on_keeps_it_shows_its_next_run_and_its_last_and_run_now_runs_it() {
        let mut s = routines_ui(true);
        s.toggle_routine(BRIEF_ID);
        assert!(s.routines.get().get(BRIEF_ID).unwrap().on, "kept");
        s.routines.update(|r| r.get_mut(BRIEF_ID).unwrap().last = Some(LastRun { at: 1_794_990_000, outcome: Outcome::OverBudget, reason: "x".into(), tokens: 201_500, conversation: None, transient: false }));
        s.run_routine_now(BRIEF_ID);
        assert_eq!(s.ran, [BRIEF_ID]);
        let rt = frames(s);
        let runs = text_of(&rt, "routine-runs-morning-brief").unwrap_or_default();
        assert!(runs.starts_with("Next: ") && runs.contains("over budget, 202k tokens"), "{runs}");
    }

    #[test]
    fn the_editor_keeps_each_change_and_a_time_that_isnt_one_says_so() {
        let mut s = routines_ui(true);
        s.edit_routine(BRIEF_ID);
        let brief = |s: &SettingsUi| s.routines.get().get(BRIEF_ID).cloned().unwrap();
        s.editing.as_mut().unwrap().time = TextEdit::new("07:45");
        s.edited();
        assert_eq!(brief(&s).schedule.minute, 7 * 60 + 45);
        s.editing.as_mut().unwrap().time = TextEdit::new("7:7");
        s.edited();
        assert_eq!(brief(&s).schedule.minute, 7 * 60 + 45, "the time it had");
        assert!(s.editing.as_ref().unwrap().error.as_deref().is_some_and(|e| e.contains("HH:MM")));
        s.editing.as_mut().unwrap().time = TextEdit::new("07:50");
        s.editing.as_mut().unwrap().budget = TextEdit::new("50,000");
        s.editing.as_mut().unwrap().instructions = TextEdit::new("Only my calendar.");
        s.edited();
        assert!(s.editing.as_ref().unwrap().error.is_none());
        s.toggle_weekday(5);
        s.pick_routine_model(2);
        s.toggle_edited();
        let b = brief(&s);
        assert_eq!((b.schedule.minute, b.budget, b.instructions.as_str()), (7 * 60 + 50, 50_000, "Only my calendar."));
        assert!(b.schedule.days.has(5) && b.on);
        assert_eq!(b.model, routines::models()[2].0);
        assert_eq!(routines::models()[0], (String::new(), "Cheap (claude-haiku-5-5)".to_owned()), "the cheap one first");
        let mut rt = frames(s);
        let els = shown(&rt);
        assert!(els.iter().any(|e| e.key.as_deref() == Some("routine-editor")));
        assert!(els.iter().any(|e| e.label.as_deref() == Some("Instructions")));
        assert!(els.iter().any(|e| e.text.as_deref() == Some("Cheap (claude-haiku-5-5)") || e.label.as_deref() == Some("Cheap (claude-haiku-5-5)")), "the model picker");
        assert_eq!(els.iter().filter(|e| e.role == "checkbox" && e.label.as_deref().is_some_and(|l| l.len() == 3)).count(), 7, "a switch a weekday");
        assert!(button(&rt, "Run now") && !button(&rt, "Delete"), "the brief can't be deleted");
        inside(&rt);
        let low = els.iter().filter(|e| e.key.is_some() || !e.role.is_empty()).filter(|e| e.rect[3] < SIZE.1 - 1.0).map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 <= SIZE.1, "the editor fits: its lowest ends at {low}");
        rt.update(|s, _| s.done_editing());
        rt.frame(1.0 / 60.0);
        assert!(text_of(&rt, "routine-runs-morning-brief").is_some(), "back to the list");
    }

    #[test]
    fn a_routine_of_the_users_can_be_added_and_deleted_but_the_brief_cannot() {
        let mut s = routines_ui(true);
        s.add_routine();
        let id = s.editing.as_ref().map(|e| e.id.clone()).expect("opened in the editor");
        assert!(id != BRIEF_ID && s.routines.get().list.len() == 2);
        let shared = s.routines.clone();
        let rt = frames(s);
        assert!(button(&rt, "Delete"));
        let mut s = routines_ui(true);
        s.routines = shared;
        s.edit_routine(&id);
        s.delete_routine();
        assert!(s.editing.is_none() && s.routines.get().list.len() == 1);
        s.edit_routine(BRIEF_ID);
        s.delete_routine();
        assert!(s.editing.is_some() && s.routines.get().get(BRIEF_ID).is_some());
    }

    #[test]
    fn the_worst_case_fits_with_every_routine_and_its_last_run() {
        let mut s = routines_ui(true);
        s.check_screen_recording = || false;
        s.check_accessibility = || false;
        s.check_signed_in = || false;
        s.refresh_status();
        s.toggle_computer_control();
        s.toggle_connected_apps();
        s.toggle_connected_apps();
        s.routines.update(|r| {
            while r.add().is_some() {}
            for routine in &mut r.list {
                routine.on = true;
                routine.name = "Weekly planning and review".into();
                routine.last = Some(LastRun { at: 1_794_990_000, outcome: Outcome::TimedOut, reason: "x".into(), tokens: 199_000, conversation: None, transient: false });
            }
        });
        assert_eq!(s.routines.get().list.len(), MAX);
        for (which, notice) in [(ShortcutFor::Capture, "⌘⇧J isn't available: ⇧⌘Space works instead."), (ShortcutFor::QuickInput, "⌃⌥J isn't available: ⌃⌥Space works instead.")] {
            s.shortcut_notice(which, None, notice.into());
        }
        s.error = Some("Couldn't save the key in the Keychain: The user name or passphrase you entered is not correct.".into());
        let rt = frames(s);
        inside(&rt);
        let low = shown(&rt).iter().filter(|e| e.key.is_some() || !e.role.is_empty()).filter(|e| e.rect[3] < SIZE.1 - 1.0).map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 <= SIZE.1, "the lowest ends at {low}");
    }

    // Memory.

    use ailfred_core::memory as core_memory;
    use std::path::Path;

    /// Settings with its memory in a fresh folder of its own (not made yet).
    fn memory_ui(name: &str) -> (SettingsUi, PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("ailfred-settings-memory-{}-{name}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dir = root.join("memory");
        let mut s = ui();
        s.memory = memory::Pane::new(dir.clone());
        (s, dir)
    }

    fn texts(rt: &Runtime<SettingsUi>) -> Vec<String> {
        shown(rt).into_iter().filter_map(|e| e.text).collect()
    }

    fn buttons(rt: &Runtime<SettingsUi>, label: &str) -> usize {
        shown(rt).iter().filter(|e| e.role == "button" && e.label.as_deref() == Some(label)).count()
    }

    /// The lowest control or keyed element ends inside the window, its padding under it.
    fn fits(rt: &Runtime<SettingsUi>) {
        inside(rt);
        let low = shown(rt).iter().filter(|e| e.key.is_some() || !e.role.is_empty()).filter(|e| e.rect[3] < SIZE.1 - 1.0).map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 <= SIZE.1, "the lowest ends at {low}");
    }

    #[test]
    fn remembering_is_on_and_switching_it_off_keeps_it_for_the_next_message() {
        let _turn = crate::settings::MEMORY_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let rt = frames(ui());
        assert!(shown(&rt).iter().any(|e| e.role == "checkbox" && e.label.as_deref() == Some(memory::SWITCH_LABEL)), "the switch is in Settings");
        assert!(button(&rt, "What it remembers…"), "and the way to what it remembers");
        fits(&rt);
        let mut s = ui();
        assert!(s.memory_on, "on by default");
        s.toggle_memory();
        assert!(!s.memory_on && !s.settings.memory() && !crate::settings::memory_now(), "off, kept, and the next message sees it");
        s.toggle_memory();
        assert!(s.memory_on && s.settings.memory() && crate::settings::memory_now());
    }

    #[test]
    fn the_memory_page_lists_each_fact_under_its_topic_with_its_source_and_date_then_the_topic_files_and_the_size() {
        let (mut s, dir) = memory_ui("list");
        core_memory::remember(&dir, "people", "Lina is in Year 3", None, "2026-11-28").unwrap();
        core_memory::remember(&dir, "people", "Sam is Lina's teacher", None, "2026-11-27").unwrap();
        core_memory::remember(&dir, "dates", "Parents' evening is on 4 December", Some("from Gmail"), "2026-11-28").unwrap();
        std::fs::create_dir_all(dir.join(core_memory::TOPICS)).unwrap();
        std::fs::write(dir.join("topics/work.md"), "- Retro on Fridays (you said, 2026-11-01)\n- Demo on Mondays (you said, 2026-11-01)\n").unwrap();
        s.open_memory();
        let rt = frames(s);
        let all = texts(&rt);
        let at = |t: &str| all.iter().position(|x| x == t).unwrap_or_else(|| panic!("{t:?} isn't shown: {all:?}"));
        assert!(at("People") < at("Lina is in Year 3") && at("Lina is in Year 3") < at("Sam is Lina's teacher") && at("Sam is Lina's teacher") < at("Dates"), "{all:?}");
        assert!(at("you said, 2026-11-28") > at("Lina is in Year 3") && at("from Gmail, 2026-11-28") > at("Dates"));
        assert!(at("Topic files") < at("work: 2 facts"));
        let bytes = std::fs::metadata(dir.join(core_memory::SUMMARY)).unwrap().len() as usize;
        assert_eq!(at(&memory::size_line(bytes)), at(&format!("{:.1} KB of 8 KB", bytes as f64 / 1024.0)));
        assert_eq!(buttons(&rt, "Forget"), 3, "one a fact");
        assert!(button(&rt, "Forget everything…") && button(&rt, "Open in Finder") && button(&rt, "Done"));
        assert!(all.iter().any(|t| t.contains("Finder") && t.contains("edit")), "says it can be edited by hand");
        assert_eq!(text_of(&rt, "memory-empty"), None);
        fits(&rt);
    }

    #[test]
    fn with_nothing_remembered_the_memory_page_says_how_it_fills() {
        let (mut s, _) = memory_ui("empty");
        s.open_memory();
        let rt = frames(s);
        assert_eq!(text_of(&rt, "memory-empty").as_deref(), Some(memory::EMPTY));
        assert_eq!(text_of(&rt, "memory-size").as_deref(), Some("0 KB of 8 KB"));
        assert_eq!(buttons(&rt, "Forget"), 0);
        assert_eq!(memory::size_line(3174), "3.1 KB of 8 KB");
        assert!(memory::size_line(9000).starts_with("8.8 KB of 8 KB"), "{}", memory::size_line(9000));
    }

    #[test]
    fn forget_takes_out_that_fact_alone_and_one_changed_on_disk_takes_nothing_and_says_so() {
        let (mut s, dir) = memory_ui("forget");
        core_memory::remember(&dir, "people", "Lina is in Year 3", None, "2026-11-28").unwrap();
        core_memory::remember(&dir, "people", "Lina is in Year 3 at Riverside", None, "2026-11-28").unwrap();
        s.open_memory();
        let mut rt = frames(s);
        rt.update(|s, _| {
            let line = s.memory.overview.as_ref().unwrap().topics[0].facts[0].line.clone();
            s.forget_fact(Path::new(core_memory::SUMMARY), &line);
            assert_eq!(s.memory.notice, None);
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(std::fs::read_to_string(dir.join(core_memory::SUMMARY)).unwrap(), "## People\n- Lina is in Year 3 at Riverside (you said, 2026-11-28)\n", "not a match: that line");
        assert!(dir.join("MEMORY.md.bak").exists());
        assert_eq!(buttons(&rt, "Forget"), 1, "read again");
        // Edited by hand while the page showed it.
        std::fs::write(dir.join(core_memory::SUMMARY), "## People\n- Lina is in Year 4 at Riverside (you said, 2026-11-28)\n").unwrap();
        rt.update(|s, _| {
            let line = s.memory.overview.as_ref().unwrap().topics[0].facts[0].line.clone();
            s.forget_fact(Path::new(core_memory::SUMMARY), &line);
        });
        rt.frame(1.0 / 60.0);
        assert!(text_of(&rt, "memory-notice").is_some_and(|t| t.contains("changed")), "{:?}", text_of(&rt, "memory-notice"));
        assert!(texts(&rt).iter().any(|t| t == "Lina is in Year 4 at Riverside"), "as it is now");
        assert!(std::fs::read_to_string(dir.join(core_memory::SUMMARY)).unwrap().contains("Year 4"), "nothing taken out");
    }

    #[test]
    fn forget_everything_asks_again_then_empties_every_memory_file_keeping_copies() {
        let (mut s, dir) = memory_ui("forget-all");
        core_memory::remember(&dir, "people", "Lina is in Year 3", None, "2026-11-28").unwrap();
        std::fs::create_dir_all(dir.join(core_memory::TOPICS)).unwrap();
        std::fs::write(dir.join("topics/work.md"), "- Retro on Fridays (you said, 2026-11-01)\n").unwrap();
        s.open_memory();
        s.ask_forget_all();
        let mut rt = frames(s);
        assert!(texts(&rt).iter().any(|t| t == memory::CONFIRM), "{:?}", texts(&rt));
        assert!(button(&rt, "Cancel") && button(&rt, "Forget everything"));
        assert!(std::fs::read_to_string(dir.join(core_memory::SUMMARY)).unwrap().contains("Lina"), "nothing yet");
        rt.update(|s, _| s.cancel_forget_all());
        rt.frame(1.0 / 60.0);
        assert!(button(&rt, "Forget everything…") && !button(&rt, "Cancel"));
        rt.update(|s, _| {
            s.ask_forget_all();
            s.forget_all();
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(std::fs::read_to_string(dir.join(core_memory::SUMMARY)).unwrap(), "");
        assert_eq!(std::fs::read_to_string(dir.join("topics/work.md")).unwrap(), "");
        assert!(dir.join("MEMORY.md.bak").exists() && dir.join("topics/work.md.bak").exists());
        assert_eq!(buttons(&rt, "Forget"), 0);
        assert!(text_of(&rt, "memory-notice").is_some_and(|t| t.contains(".bak")));
    }

    #[test]
    fn open_in_finder_makes_the_memory_folder_owner_only_when_it_isnt_there() {
        use std::os::unix::fs::PermissionsExt;
        let (mut s, dir) = memory_ui("finder");
        s.open_memory_folder();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(s.memory.opened, [dir]);
    }

    #[test]
    fn a_long_memory_scrolls_inside_the_window_with_its_buttons_in_reach() {
        let (mut s, dir) = memory_ui("long");
        for i in 0..80 {
            core_memory::remember(&dir, &format!("topic {}", i % 7), &format!("Fact number {i} about something the user said once"), None, "2026-11-28").unwrap();
        }
        s.memory_on = false;
        s.open_memory();
        s.memory.notice = Some("That fact changed in the file since it was shown, so nothing was forgotten.".into());
        let rt = frames(s);
        let scroll = shown(&rt).into_iter().find(|e| e.key.as_deref() == Some("memory-scroll")).expect("a scrolling list");
        assert!(scroll.rect[1] + scroll.rect[3] <= SIZE.1 - 24.0, "{:?}", scroll.rect);
        let actions = shown(&rt).into_iter().find(|e| e.role == "button" && e.label.as_deref() == Some("Forget everything…")).expect("Forget everything");
        assert!(actions.rect[1] + actions.rect[3] <= SIZE.1 - 24.0, "{:?}", actions.rect);
        assert!(text_of(&rt, "memory-off").is_some(), "says what off means");
        inside(&rt);
    }

    #[test]
    fn the_version_names_the_build_a_bundle_was_made_from_and_says_so_when_it_wasnt() {
        assert_eq!(version_line(Some("119")), format!("Ailfred {} (build 119)", env!("CARGO_PKG_VERSION")));
        assert_eq!(version_line(None), format!("Ailfred {} (development build)", env!("CARGO_PKG_VERSION")));
        assert_eq!(version_line(Some("")), version_line(None));
    }

    #[test]
    fn both_shortcuts_can_be_recorded() {
        let mut rt = frames(ui());
        let els = shown(&rt);
        for label in ["Capture area", "Quick input"] {
            assert!(els.iter().any(|e| e.label.as_deref() == Some(label)), "{label}");
        }
        let default: Shortcut = "ctrl+alt+space".parse().unwrap();
        rt.update(|s, _| assert_eq!(s.quick_recorder.shortcut(), Some(&default)));
    }

    #[test]
    fn a_taken_quick_input_shortcut_shows_the_one_that_works_and_says_why() {
        let mut s = ui();
        let fallback: Shortcut = "ctrl+alt+space".parse().unwrap();
        s.shortcut_notice(ShortcutFor::QuickInput, Some(fallback.clone()), "⌃⌥J isn't available: ⌃⌥Space works instead.".into());
        assert_eq!(s.quick_recorder.shortcut(), Some(&fallback));
        assert!(s.capture_notice.is_none());
        let rt = frames(s);
        let els = shown(&rt);
        let notice = els.iter().find(|e| e.key.as_deref() == Some("quick-notice")).and_then(|e| e.text.clone());
        assert!(notice.is_some_and(|n| n.contains("⌃⌥J")));
        let low = els.iter().filter(|e| e.role == "button" || e.role == "checkbox").map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 + 20.0 <= SIZE.1, "inside the window: {low}");
    }

    #[test]
    fn a_shortcut_that_cant_be_had_at_all_stays_shown_and_recording_it_again_retries() {
        let mut s = ui();
        let saved = s.recorder.shortcut().cloned();
        s.shortcut_notice(ShortcutFor::Capture, None, "⇧⌘Space isn't available.".into());
        assert_eq!(s.recorder.shortcut(), saved.as_ref(), "the saved one, unregistered");
        assert!(s.capture_notice.is_some() && s.quick_notice.is_none());
    }

    #[test]
    fn screen_recording_off_says_so_and_offers_system_settings() {
        let mut s = ui();
        s.check_screen_recording = || false;
        s.refresh_status();
        let rt = frames(s);
        let els = shown(&rt);
        assert!(els.iter().any(|e| e.key.as_deref() == Some("permissions")));
        let says = |key: &str| els.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text.clone()).unwrap_or_default();
        assert!(says("screen-recording").contains("Off"), "{:?}", says("screen-recording"));
        assert!(els.iter().any(|e| e.role == "button" && e.label.as_deref() == Some("Open System Settings…")), "a way there");
        // The lowest control (the page itself fills the window); an error line (about 20) fits under it.
        let low = els.iter().filter(|e| e.role == "button" || e.role == "checkbox").map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 + 20.0 <= SIZE.1, "inside the window: {low}");
    }

    #[test]
    fn screen_recording_on_says_so_without_the_button() {
        let mut s = ui();
        s.check_screen_recording = || true;
        s.refresh_status();
        let rt = frames(s);
        let els = shown(&rt);
        let line = els.iter().find(|e| e.key.as_deref() == Some("screen-recording")).and_then(|e| e.text.clone()).unwrap_or_default();
        assert!(line.contains("On"), "{line:?}");
        assert!(!els.iter().any(|e| e.label.as_deref() == Some("Open System Settings…")));
    }

    #[test]
    fn coming_back_to_the_window_checks_again() {
        // Turned on in System Settings while Settings stayed open.
        static ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut s = ui();
        s.check_screen_recording = || ALLOWED.load(std::sync::atomic::Ordering::Relaxed);
        s.refresh_status();
        let mut rt = frames(s);
        rt.update(|s, _| assert_eq!(s.screen_recording, Some(false)));
        ALLOWED.store(true, std::sync::atomic::Ordering::Relaxed);
        rt.window_focus(false);
        rt.window_focus(true);
        rt.frame(1.0 / 60.0);
        rt.update(|s, _| assert_eq!(s.screen_recording, Some(true)));
    }

    #[test]
    fn the_window_shows_the_model_the_key_field_and_where_replies_come_from_all_inside_it() {
        let mut s = ui();
        s.refresh_status();
        let mut rt = Runtime::new(s, view, SIZE, Env::new(true, 2.0));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let els: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
        for key in ["model-section", "api-key", "status"] {
            assert!(els.iter().any(|e| e.key.as_deref() == Some(key)), "{key}");
        }
        assert!(els.iter().any(|e| e.label.as_deref() == Some("Anthropic API key")));
        let fields: Vec<_> = els.iter().filter(|e| e.label.as_deref() == Some("Anthropic API key")).map(|e| (e.role, e.path.clone(), rt.element_is_secure(&e.path))).collect();
        assert!(fields.iter().any(|(_, _, secure)| *secure), "the key is hidden: {fields:?}");
        // The content ends with the Reduce Motion checkbox, under the model's section; the
        // padding (24) and an error line (about 20) fit under it.
        let low = els.iter().filter(|e| e.role == "checkbox").map(|e| e.rect[1] + e.rect[3]).fold(0.0, f32::max);
        assert!(low + 24.0 + 20.0 <= SIZE.1, "the checkbox ends at {low}, the window at {}", SIZE.1);
    }
}
