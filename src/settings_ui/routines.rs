//! Settings › Routines: each routine's switch, schedule, next and last run, with Edit… and Run
//! now; the editor (name, time, weekdays, model, budget, instructions) takes the whole window
//! while open. Each change is kept as it's made. The routines run only with the connected apps
//! on, which the section says when they're off; it says so too when Ailfred's notifications are
//! off in System Settings, with a way there.

use ailfred_core::routine::schedule::{self, Local};
use ailfred_core::routine::{self as core, Routine, Schedule, Weekdays};
use rune::{El, TextEdit, col, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit, SegmentedControl, TextArea, TextInput};

use super::SettingsUi;
use crate::model;

/// The routine being edited, and its text fields as typed.
pub(super) struct Editor {
    pub(super) id: String,
    pub(super) name: TextEdit,
    pub(super) time: TextEdit,
    pub(super) budget: TextEdit,
    pub(super) instructions: TextEdit,
    /// What was typed that can't be kept (a time that isn't one), until it's fixed.
    pub(super) error: Option<String>,
}

/// The models a routine can run on: the cheap one (none named), then the chat's Claude models,
/// as ids on pi's default provider.
pub fn models() -> Vec<(String, String)> {
    let cheap = (String::new(), format!("Cheap ({})", core::CHEAP_MODEL));
    std::iter::once(cheap).chain(model::MODELS.iter().filter(|(id, _)| *id != model::PI).map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))).collect()
}

/// When it runs, in words: "Weekdays 08:30".
pub fn schedule_line(routine: &Routine) -> String {
    format!("{} {}", routine.schedule.days.label(), routine.schedule.time())
}

/// Its next run and its last, in words, at `now`.
pub fn runs_line(routine: &Routine, now: i64, running: bool) -> String {
    let next = match routine.next(&Local, now) {
        _ if running => "Running now…".to_owned(),
        Some(at) if at <= now => "Next: now".to_owned(),
        Some(at) => format!("Next: {}", schedule::describe(&Local, at)),
        None if routine.on => "Next: never (no weekday)".to_owned(),
        None => "Off".to_owned(),
    };
    let last = routine.last.as_ref().map(|last| {
        let tokens = if last.tokens >= 1000 { format!("{}k", last.tokens.div_ceil(1000)) } else { last.tokens.to_string() };
        format!(" · Last: {}, {}, {tokens} tokens", schedule::describe(&Local, last.at), last.outcome.label())
    });
    format!("{next}{}", last.unwrap_or_default())
}

impl SettingsUi {
    /// A routine's switch: kept, and the timer looks again.
    pub(super) fn toggle_routine(&mut self, id: &str) {
        self.routines.update(|routines| {
            if let Some(routine) = routines.get_mut(id) {
                routine.on = !routine.on;
            }
        });
    }

    /// Edit…: the editor opens on routine `id`.
    pub(super) fn edit_routine(&mut self, id: &str) {
        let Some(routine) = self.routines.get().get(id).cloned() else { return };
        self.editing = Some(Editor {
            id: routine.id.clone(),
            name: TextEdit::new(&routine.name),
            time: TextEdit::new(routine.schedule.time()),
            budget: TextEdit::new(routine.budget.to_string()),
            instructions: TextEdit::new(&routine.instructions),
            error: None,
        });
    }

    /// Done: the editor closes (what it changed is kept already).
    pub(super) fn done_editing(&mut self) {
        self.editing = None;
    }

    /// The editor's routine changed as `change` says, kept at once.
    fn change_edited(&mut self, change: impl FnOnce(&mut Routine)) {
        let Some(id) = self.editing.as_ref().map(|e| e.id.clone()) else { return };
        self.routines.update(|routines| {
            if let Some(routine) = routines.get_mut(&id) {
                change(routine);
            }
        });
    }

    /// The editor's text fields, as typed: kept where they make sense; a time that isn't one
    /// says so and keeps the time it had.
    pub(super) fn edited(&mut self) {
        let Some(editor) = &mut self.editing else { return };
        let name = editor.name.text.trim().to_owned();
        let instructions = editor.instructions.text.clone();
        let minute = Schedule::parse_time(&editor.time.text);
        let budget = editor.budget.text.trim().replace(['_', ',', ' '], "").parse::<u64>().ok().filter(|b| *b >= 1000);
        editor.error = match (minute, budget) {
            (None, _) => Some("The time is HH:MM on a 24-hour clock, like 08:30.".into()),
            (_, None) => Some("The budget is a number of tokens, 1000 or more.".into()),
            _ => None,
        };
        self.change_edited(|routine| {
            if !name.is_empty() {
                routine.name = name;
            }
            routine.instructions = instructions;
            if let Some(minute) = minute {
                routine.schedule.minute = minute;
            }
            if let Some(budget) = budget {
                routine.budget = budget;
            }
        });
    }

    /// A weekday clicked in the editor: on or off.
    pub(super) fn toggle_weekday(&mut self, weekday: u32) {
        self.change_edited(|routine| routine.schedule.days = routine.schedule.days.with(weekday, !routine.schedule.days.has(weekday)));
    }

    /// The editor's switch.
    pub(super) fn toggle_edited(&mut self) {
        self.change_edited(|routine| routine.on = !routine.on);
    }

    /// A model's segment picked in the editor: segment `index` of [`models`] (one past them is
    /// the routine's own, kept as it is).
    pub(super) fn pick_routine_model(&mut self, index: usize) {
        let Some((id, _)) = models().get(index).cloned() else { return };
        self.change_edited(|routine| routine.model = id);
    }

    /// New routine: one of the user's, off, opened in the editor.
    pub(super) fn add_routine(&mut self) {
        if let Some(id) = self.routines.update(|routines| routines.add()) {
            self.edit_routine(&id);
        }
    }

    /// Delete, in the editor: the routine goes (never the brief), and so does the editor.
    pub(super) fn delete_routine(&mut self) {
        let Some(id) = self.editing.as_ref().map(|e| e.id.clone()) else { return };
        if self.routines.update(|routines| routines.remove(&id)) {
            self.editing = None;
        }
    }

    /// Run now: the host runs routine `id` at once (only with the connected apps on).
    pub(super) fn run_routine_now(&mut self, id: &str) {
        if !self.connected_apps {
            return;
        }
        #[cfg(test)]
        self.ran.push(id.to_owned());
        let id = id.to_owned();
        if let Some(host) = &self.host {
            host.update(move |host, _| host.run_routine(id, true));
        }
    }
}

/// The button beside the line saying Ailfred's notifications are off.
pub(super) const NOTIFICATIONS_BUTTON: &str = "Open System Settings…";

/// What says Ailfred's notifications are off (macOS said so): a routine's result shows only in
/// the menu bar.
const NOTIFICATIONS_OFF: &str = "Notifications are off for Ailfred in System Settings.";

/// What tells the user the routines don't run, while the connected apps are off.
const OFF: &str = "Routines read your connected apps: turn Connected apps on for them to run.";

/// The section in Settings' column: a row per routine, New routine while there's room.
pub(super) fn section(s: &SettingsUi, k: &Kit, title: El) -> El {
    let routines = s.routines.get();
    let running = s.routines.running();
    let now = (s.clock)();
    let mut head = row().w_full().items_center().gap(8.0).child(title.grow(1.0));
    if routines.list.len() < core::MAX {
        head = head.child(Button::new("New routine").control_size(ControlSize::Small).on_press(|s: &mut SettingsUi| s.add_routine()).build(k));
    }
    let mut section = col().key("routines").gap(6.0).child(head);
    if let Some(problem) = s.routines.problem() {
        section = section.child(text(problem).key("routines-problem").wrap().font(k.ty.small).color(k.c.text_weak));
    }
    if !s.connected_apps {
        section = section.child(text(OFF).key("routines-off").wrap().font(k.ty.small).color(k.c.text_weak));
    }
    if s.notifications_off {
        let open = Button::new(NOTIFICATIONS_BUTTON).control_size(ControlSize::Small).on_press(|_: &mut SettingsUi| crate::open(crate::notify::SETTINGS_URL));
        let line = text(NOTIFICATIONS_OFF).key("notifications-off").wrap().font(k.ty.small).color(k.c.text_weak).grow(1.0);
        section = section.child(row().w_full().items_center().gap(8.0).child(line).child(open.build(k)));
    }
    for routine in &routines.list {
        let (edit, run) = (routine.id.clone(), routine.id.clone());
        let is_running = running.contains(&routine.id);
        let switch = Checkbox::new(routine.on).label(routine.name.clone()).on_toggle({
            let id = routine.id.clone();
            move |s: &mut SettingsUi| s.toggle_routine(&id)
        });
        let line = row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(switch.build(k))
            .child(text(schedule_line(routine)).font(k.ty.small).color(k.c.text_weak).grow(1.0))
            .child(Button::new("Edit…").control_size(ControlSize::Small).on_press(move |s: &mut SettingsUi| s.edit_routine(&edit)).build(k))
            .child(Button::new("Run now").control_size(ControlSize::Small).disabled(!s.connected_apps || is_running).on_press(move |s: &mut SettingsUi| s.run_routine_now(&run)).build(k));
        let runs = text(runs_line(routine, now, is_running)).key(format!("routine-runs-{}", routine.id)).wrap().font(k.ty.small).color(k.c.text_weak).pl(28.0);
        section = section.child(col().key(format!("routine-{}", routine.id)).gap(2.0).child(line).child(runs));
    }
    section
}

/// The editor, in place of Settings' columns.
pub(super) fn editor(s: &SettingsUi, editor: &Editor, k: &Kit) -> El {
    let Some(routine) = s.routines.get().get(&editor.id).cloned() else {
        return col().child(Button::new("Done").on_press(|s: &mut SettingsUi| s.done_editing()).build(k));
    };
    let label = |t: &str| text(t.to_owned()).font(k.ty.ui_medium).color(k.c.text_strong);
    let head = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(label(&format!("Routine: {}", routine.name)).grow(1.0))
        .child(Button::new("Done").variant(ButtonVariant::Contrast).on_press(|s: &mut SettingsUi| s.done_editing()).build(k));
    let name = TextInput::new(&editor.name).label("Name").on_edit(|s: &mut SettingsUi| &mut s.editing.as_mut().expect("editing").name).on_change(|s: &mut SettingsUi, _| s.edited()).build(k);
    let time = TextInput::new(&editor.time).label("Time").width(Some(90.0)).on_edit(|s: &mut SettingsUi| &mut s.editing.as_mut().expect("editing").time).on_change(|s: &mut SettingsUi, _| s.edited()).build(k);
    let budget = TextInput::new(&editor.budget)
        .label("Budget (tokens a run)")
        .width(Some(170.0))
        .on_edit(|s: &mut SettingsUi| &mut s.editing.as_mut().expect("editing").budget)
        .on_change(|s: &mut SettingsUi, _| s.edited())
        .build(k);
    let mut days = row().key("weekdays").gap(10.0).items_center();
    for (weekday, short) in Weekdays::SHORT.iter().enumerate() {
        let day = weekday as u32;
        days = days.child(Checkbox::new(routine.schedule.days.has(day)).label(*short).on_toggle(move |s: &mut SettingsUi| s.toggle_weekday(day)).build(k));
    }
    let mut choices = models();
    let mut selected = choices.iter().position(|(id, _)| *id == routine.model.trim());
    if selected.is_none() {
        choices.push((routine.model.clone(), format!("Other: {}", routine.model)));
        selected = Some(choices.len() - 1);
    }
    let labels: Vec<&str> = choices.iter().map(|(_, label)| label.as_str()).collect();
    let models = SegmentedControl::new(&labels, selected).label("Model").on_pick(|s: &mut SettingsUi, i, _| s.pick_routine_model(i)).build(k);
    let instructions = TextArea::new(&editor.instructions)
        .label("Instructions")
        .rows(14)
        .on_edit(|s: &mut SettingsUi| &mut s.editing.as_mut().expect("editing").instructions)
        .on_change(|s: &mut SettingsUi, _| s.edited())
        .build(k);
    let id = routine.id.clone();
    let mut actions = row()
        .gap(8.0)
        .items_center()
        .child(Button::new("Run now").disabled(!s.connected_apps || s.routines.running().contains(&routine.id)).on_press(move |s: &mut SettingsUi| s.run_routine_now(&id)).build(k));
    if !routine.builtin {
        actions = actions.child(Button::new("Delete").variant(ButtonVariant::Danger).on_press(|s: &mut SettingsUi| s.delete_routine()).build(k));
    }
    let running = s.routines.running().contains(&routine.id);
    let mut page = col()
        .key("routine-editor")
        .w_full()
        .gap(12.0)
        .child(head)
        .child(name)
        .child(Checkbox::new(routine.on).label("Runs on its schedule").on_toggle(|s: &mut SettingsUi| s.toggle_edited()).build(k))
        .child(row().gap(16.0).items_end().child(time).child(budget).child(text(format!("At most {} min a run.", crate::routines::TIME_LIMIT.as_secs() / 60)).font(k.ty.small).color(k.c.text_weak)))
        .child(days)
        .child(models)
        .child(instructions)
        .child(text(runs_line(&routine, (s.clock)(), running)).key("routine-runs").wrap().font(k.ty.small).color(k.c.text_weak));
    if !s.connected_apps {
        page = page.child(text(OFF).key("routines-off").wrap().font(k.ty.small).color(k.c.text_weak));
    }
    if let Some(error) = &editor.error {
        page = page.child(text(error.clone()).key("routine-error").wrap().font(k.ty.small).color(k.c.text_weak));
    }
    page.child(actions)
}
