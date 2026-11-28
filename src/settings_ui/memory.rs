//! Settings › Memory: the switch ("Remember what I tell you"), and a page that takes the window
//! while open (as the routine editor does) with what Ailfred remembers: `MEMORY.md`'s facts under
//! their topics with their source and date, each with Forget, the topic files with how many facts
//! they have, the size against what reaches a model, Forget everything (asked twice), and the
//! folder in Finder. The files are read again each time the page shows and after each change: no
//! watcher (`docs/memory.md`).

use std::path::{Path, PathBuf};

use ailfred_core::memory::{self, Overview};
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit};

use super::SettingsUi;

pub const SWITCH_LABEL: &str = "Remember what I tell you";
pub const EMPTY: &str = "Nothing yet. Tell Ailfred about your people, dates and commitments and it will keep them here.";
pub const CONFIRM: &str = "Forget everything — this can't be undone in Ailfred";
const DESCRIPTION: &str = "Ailfred keeps short notes about your life (people, dates, commitments) and every model reads them. Off, no model gets them and pi can't save any; the files stay as they are.";
const HINT: &str = "It's plain Markdown in a folder of yours: open it in Finder to read or edit it yourself.";
const CHANGED: &str = "That fact changed in the file since it was shown, so nothing was forgotten. This is the memory as it is now.";

/// The memory page's state: its folder, what was read there last, and what the page says.
pub(super) struct Pane {
    pub(super) dir: PathBuf,
    /// What the folder held when last read; why it couldn't be read.
    pub(super) overview: Result<Overview, String>,
    /// Whether the page is open (in place of Settings' columns).
    pub(super) open: bool,
    /// Forget everything pressed once: the page asks again.
    pub(super) confirming: bool,
    /// What happened to the last change, when it needs saying.
    pub(super) notice: Option<String>,
    /// The folders Open in Finder opened (tests: nothing is opened).
    #[cfg(test)]
    pub(super) opened: Vec<PathBuf>,
}

impl Pane {
    /// The memory in `dir`, not read yet (Settings reads it when it shows it).
    pub(super) fn new(dir: PathBuf) -> Pane {
        Pane {
            dir,
            overview: Ok(Overview::default()),
            open: false,
            confirming: false,
            notice: None,
            #[cfg(test)]
            opened: Vec::new(),
        }
    }

    /// Reads the folder again.
    pub(super) fn read(&mut self) {
        self.overview = memory::overview(&self.dir).map_err(|e| e.to_string());
    }
}

/// "3.1 KB of 8 KB": `MEMORY.md`'s size against what a model gets of it.
pub fn size_line(bytes: usize) -> String {
    let cap = memory::CAP / 1024;
    let size = if bytes == 0 { "0 KB".to_owned() } else { format!("{:.1} KB", bytes as f64 / 1024.0) };
    if bytes > memory::CAP {
        return format!("{size} of {cap} KB: the models get the first {cap} KB");
    }
    format!("{size} of {cap} KB")
}

/// "work: 3 facts".
fn file_line(file: &memory::TopicFile) -> String {
    match file.facts {
        Some(1) => format!("{}: 1 fact", file.name),
        Some(n) => format!("{}: {n} facts", file.name),
        None => format!("{}: can't be read", file.name),
    }
}

impl SettingsUi {
    /// The switch: kept, and handed to the app (pi starts again for the next message, without
    /// the memory or with it; Claude reads the switch as each message is sent).
    pub(super) fn toggle_memory(&mut self) {
        self.memory_on = !self.memory_on;
        self.settings.set_memory(self.memory_on);
        let on = self.memory_on;
        if let Some(host) = &self.host {
            host.update(move |host, _| host.set_memory(on));
        }
    }

    /// The page opens, read afresh.
    pub(super) fn open_memory(&mut self) {
        self.memory.open = true;
        self.memory.confirming = false;
        self.memory.notice = None;
        self.memory.read();
    }

    /// Done: back to Settings' columns.
    pub(super) fn close_memory(&mut self) {
        self.memory.open = false;
        self.memory.confirming = false;
    }

    /// Forget, on one fact: that line out of `file` (`MEMORY.md`), if it's still there as shown;
    /// else the page says so. Read again either way.
    pub(super) fn forget_fact(&mut self, file: &Path, line: &str) {
        self.memory.notice = match memory::forget_line(&self.memory.dir, file, line) {
            Ok(true) => None,
            Ok(false) => Some(CHANGED.to_owned()),
            Err(e) => Some(format!("Nothing was forgotten: {e}")),
        };
        self.memory.read();
    }

    /// Forget everything, the first time: the page asks again.
    pub(super) fn ask_forget_all(&mut self) {
        self.memory.confirming = true;
    }

    pub(super) fn cancel_forget_all(&mut self) {
        self.memory.confirming = false;
    }

    /// Forget everything, confirmed: every memory file emptied (each kept as `.bak`).
    pub(super) fn forget_all(&mut self) {
        self.memory.confirming = false;
        self.memory.notice = Some(match memory::forget_all(&self.memory.dir) {
            Ok(_) => "Everything was forgotten. A copy of each file as it was is in the memory folder (.bak) until the next forget.".to_owned(),
            Err(e) => format!("Nothing was forgotten: {e}"),
        });
        self.memory.read();
    }

    /// Open in Finder: the memory folder (made, owner-only, when it isn't there yet).
    pub(super) fn open_memory_folder(&mut self) {
        if let Err(e) = memory::ensure_dir(&self.memory.dir) {
            self.memory.notice = Some(format!("The memory folder couldn't be made: {e}"));
            return;
        }
        #[cfg(test)]
        self.memory.opened.push(self.memory.dir.clone());
        #[cfg(not(test))]
        crate::open(&self.memory.dir.to_string_lossy());
    }
}

/// The switch in Settings' column, with the way to the page (which says what it does: the
/// columns have no room for more).
pub(super) fn switch(s: &SettingsUi, k: &Kit) -> El {
    row()
        .key("memory")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(Checkbox::new(s.memory_on).label(SWITCH_LABEL).on_toggle(|s: &mut SettingsUi| s.toggle_memory()).build(k).grow(1.0))
        .child(Button::new("What it remembers…").control_size(ControlSize::Small).on_press(|s: &mut SettingsUi| s.open_memory()).build(k))
}

/// The page, in place of Settings' columns.
pub(super) fn page(s: &SettingsUi, k: &Kit) -> El {
    let pane = &s.memory;
    let label = |t: &str| text(t.to_owned()).font(k.ty.ui_medium).color(k.c.text_strong);
    let weak = |t: String| text(t).wrap().font(k.ty.small).color(k.c.text_weak);
    let head = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(label("Memory").grow(1.0))
        .child(Button::new("Done").variant(ButtonVariant::Contrast).on_press(|s: &mut SettingsUi| s.close_memory()).build(k));
    let switch = Checkbox::new(s.memory_on).label(SWITCH_LABEL).on_toggle(|s: &mut SettingsUi| s.toggle_memory()).build(k);
    let finder = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(weak(HINT.to_owned()).key("memory-hint").grow(1.0))
        .child(Button::new("Open in Finder").control_size(ControlSize::Small).on_press(|s: &mut SettingsUi| s.open_memory_folder()).build(k));
    let switch = col().gap(2.0).child(switch).child(text(DESCRIPTION).key("description").wrap().font(k.ty.text_xsmall.lh(15.6)).color(k.c.std_text).pl(28.0));
    let mut page = col().key("memory-page").w_full().grow(1.0).min_h(0.0).gap(12.0).child(head).child(switch);
    if !s.memory_on {
        page = page.child(weak("Off: no model gets these notes and pi can't save new ones. They stay in the folder as they are.".to_owned()).key("memory-off"));
    }
    page = page.child(finder);
    if let Some(notice) = &pane.notice {
        page = page.child(weak(notice.clone()).key("memory-notice"));
    }
    let overview = match &pane.overview {
        Ok(overview) => overview,
        Err(why) => return page.child(weak(format!("The memory couldn't be read: {why}")).key("memory-error")),
    };
    page = page.child(weak(size_line(overview.bytes)).key("memory-size"));
    if overview.is_empty() {
        return page.child(weak(EMPTY.to_owned()).key("memory-empty"));
    }
    let mut list = col().key("memory-list").w_full().gap(6.0);
    for (t, topic) in overview.topics.iter().enumerate() {
        let heading = if topic.heading.is_empty() { "No topic".to_owned() } else { topic.heading.clone() };
        list = list.child(text(heading).key(format!("memory-topic-{t}")).font(k.ty.ui_medium).color(k.c.text_strong).pt(if t == 0 { 0.0 } else { 6.0 }));
        for (f, fact) in topic.facts.iter().enumerate() {
            let said = match (&fact.source, &fact.date) {
                (Some(source), Some(date)) => format!("{source}, {date}"),
                _ => "no source or date".to_owned(),
            };
            let line = fact.line.clone();
            let words = col().gap(1.0).grow(1.0).child(text(fact.words.clone()).wrap().font(k.ty.ui).color(k.c.text_strong)).child(weak(said));
            let forget = Button::new("Forget").control_size(ControlSize::Small).on_press(move |s: &mut SettingsUi| s.forget_fact(Path::new(memory::SUMMARY), &line)).build(k);
            list = list.child(row().key(format!("memory-fact-{t}-{f}")).w_full().items_center().gap(10.0).pl(12.0).child(words).child(forget));
        }
    }
    if !overview.files.is_empty() {
        list = list.child(text("Topic files").key("memory-files").font(k.ty.ui_medium).color(k.c.text_strong).pt(6.0));
        for (i, file) in overview.files.iter().enumerate() {
            list = list.child(weak(file_line(file)).key(format!("memory-file-{i}")).pl(12.0));
        }
    }
    let scroll = col().key("memory-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec::default()).scroll_edge_fade(12.0).child(list);
    let actions = if pane.confirming {
        row()
            .key("memory-confirm")
            .w_full()
            .items_center()
            .gap(8.0)
            .child(weak(CONFIRM.to_owned()).grow(1.0))
            .child(Button::new("Cancel").on_press(|s: &mut SettingsUi| s.cancel_forget_all()).build(k))
            .child(Button::new("Forget everything").variant(ButtonVariant::Danger).on_press(|s: &mut SettingsUi| s.forget_all()).build(k))
    } else {
        row().child(Button::new("Forget everything…").variant(ButtonVariant::Danger).on_press(|s: &mut SettingsUi| s.ask_forget_all()).build(k))
    };
    page.child(scroll).child(actions)
}
