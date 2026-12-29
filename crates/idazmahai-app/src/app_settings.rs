//! App settings, behind the gear on the rail: what affects the whole app. Sections on the left, the
//! settings of one in the middle, and on the right what the selected one does and its saved
//! value. Everything is saved to `config.toml` as it is changed. Which columns a table shows
//! is in each module's own Settings tab ([`crate::column_settings`]).

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, Entity, FontWeight, ScrollHandle, Stateful, Subscription, Window, div, px,
    relative,
};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::clock::SystemClock;
use idazmahai_engine::config::{self, Config, check_backups_keep, check_lock_after};
use idazmahai_engine::maintenance::{self, Backup};
use idazmahai_engine::paths::Paths;
use idazmahai_engine::screen::{Secret, Tone};

use crate::keys;
use crate::modules;
use crate::shell::{Shell, status_bar};
use crate::theme::*;
use crate::widgets::*;

/// The sections, in order.
const SECTIONS: [&str; 5] = ["Appearance", "Shortcuts", "Locking", "Data and backups", "Modules"];
/// Backups listed; the rest are only counted.
const BACKUPS: usize = 8;

/// One line that can be selected.
#[derive(Clone, PartialEq)]
enum Row {
    Look(Choice),
    /// An action's key, its label, and the modules it works in.
    Key(Action, &'static str, Vec<Module>),
    LockAfter,
    LockNever,
    LockAfterSleep,
    /// A row of Me → Security.
    Go(Secret),
    Folder,
    BackupsKeep,
    Health,
    Module(Module),
}

/// What is being typed.
enum Edit {
    /// The value of a row, with what is wrong with it.
    Value(Entity<InputState>, Option<String>),
    /// Waiting for the new key of an action, and why the last one won't do.
    Key(Option<String>),
    /// The search over the shortcuts.
    Search,
}

/// The state of the app settings.
pub struct AppSettings {
    /// They are on the screen, instead of a module.
    pub open: bool,
    config: Config,
    /// `None`: nothing is saved (a test).
    paths: Option<Paths>,
    section: usize,
    row: usize,
    edit: Option<Edit>,
    /// The search over the shortcuts, while there is one.
    search: Option<Entity<InputState>>,
    backups: Vec<Backup>,
    /// What the last check of the database said, and when.
    health: Option<(Result<(), String>, String)>,
    scroll: ScrollHandle,
    _changes: Option<Subscription>,
}

impl AppSettings {
    /// The settings as `config` has them. Takes over the look and the keys it chose.
    pub fn new(config: Config, paths: Option<Paths>) -> Self {
        for c in Choice::ALL {
            let saved = word(&config, c);
            c.choose(c.options().iter().position(|o| o.eq_ignore_ascii_case(saved)).unwrap_or(0));
        }
        for (a, ..) in keys::changeable() {
            // One that is taken by now is left out, rather than running two things.
            if let Some(k) = config.keys.get(&format!("{a:?}")).filter(|k| keys::taken(a, k).is_none()) {
                keys::choose(a, Some(k));
            }
        }
        Self {
            open: false,
            config,
            paths,
            section: 0,
            row: 0,
            edit: None,
            search: None,
            backups: vec![],
            health: None,
            scroll: ScrollHandle::new(),
            _changes: None,
        }
    }

    /// The time without input after which the app locks; `None` is never.
    pub fn auto_lock(&self) -> Option<std::time::Duration> {
        self.config.auto_lock()
    }

    /// The app locks when the computer has been asleep.
    pub fn lock_after_sleep(&self) -> bool {
        self.config.security.lock_after_sleep
    }

    /// Whether a module has its icon on the rail. All can still be opened by key.
    pub fn on_rail(&self, m: Module) -> bool {
        !can_hide(m) || !self.config.app.hidden.contains(&format!("{m:?}"))
    }

    fn save(&self, table: &str, key: &str, value: toml_edit::Item) -> Result<(), String> {
        let Some(p) = &self.paths else { return Ok(()) };
        config::edit(&p.config_file(), |doc| {
            let t = doc.entry(table).or_insert_with(toml_edit::table);
            if let Some(t) = t.as_table_like_mut() {
                match value {
                    toml_edit::Item::None => drop(t.remove(key)),
                    v => drop(t.insert(key, v)),
                }
            }
        })
        .map_err(|e| format!("{e:#}"))
    }
}

/// The saved word of a choice.
fn word(c: &Config, of: Choice) -> &str {
    match of {
        Choice::Theme => &c.app.theme,
        Choice::RowHeight => &c.app.row_height,
        Choice::TextSize => &c.app.text_size,
        Choice::RowNumbers => &c.app.row_numbers,
        Choice::Dates => &c.app.dates,
    }
}

/// The key a choice is saved under, its name, and what it does.
fn about(c: Choice) -> (&'static str, &'static str, &'static str) {
    match c {
        Choice::Theme => ("theme", "Theme", "The colours of every screen."),
        Choice::RowHeight => ("row_height", "Row height", "How close the rows of a table are."),
        Choice::TextSize => ("text_size", "Text size", "The size of ordinary text. Small labels stay as they are."),
        Choice::RowNumbers => ("row_numbers", "Row numbers", "Numbers beside the rows of a table."),
        Choice::Dates => ("dates", "Date format", "How tables and details write dates. Forms always use 2026-12-31."),
    }
}

/// Tasks always stays, so there is a module to start from. Me has its own place on the rail.
fn can_hide(m: Module) -> bool {
    !matches!(m, Module::Tasks | Module::Account)
}

fn label(c: Choice, i: usize) -> String {
    let o = c.options()[i];
    if c == Choice::TextSize { format!("{o}px") } else { sentence(o) }
}

fn size(bytes: u64) -> String {
    match bytes as f64 / 1_048_576. {
        mb if mb < 0.1 => format!("{:.0} KB", bytes as f64 / 1024.),
        mb => format!("{mb:.1} MB"),
    }
}

impl Shell {
    // ───────────────────────────── rows ─────────────────────────────

    fn setting_rows(&self, cx: &Context<Self>) -> Vec<Row> {
        match self.app.section {
            0 => Choice::ALL.map(Row::Look).to_vec(),
            1 => {
                let find =
                    self.app.search.as_ref().map(|i| i.read(cx).value().trim().to_lowercase()).unwrap_or_default();
                keys::changeable()
                    .into_iter()
                    .filter(|(a, l, _)| l.to_lowercase().contains(&find) || keys::key(*a) == find)
                    .map(|(a, l, m)| Row::Key(a, l, m))
                    .collect()
            }
            2 => vec![
                Row::LockAfter,
                Row::LockNever,
                Row::LockAfterSleep,
                Row::Go(Secret::Password),
                Row::Go(Secret::TwoFactor),
            ],
            3 => vec![Row::Folder, Row::BackupsKeep, Row::Health],
            _ => {
                let shown = self.ws.modules.iter().map(|m| m.module).filter(|m| *m != Module::Account);
                shown.map(Row::Module).collect()
            }
        }
    }

    /// Opens the app settings.
    pub fn open_app_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.form.is_some() {
            self.ws.toast("finish the form first: save or discard it", true);
        } else {
            self.app.open = true;
            self.open_section(self.app.section, window, cx);
        }
        cx.notify();
    }

    fn open_section(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.app.section = i;
        self.app.row = 0;
        self.app.edit = None;
        self.app.search = None;
        self.app.scroll = ScrollHandle::new();
        self.app.backups = self.app.paths.as_ref().map(maintenance::backups).unwrap_or_default();
        self.focus.focus(window, cx);
        cx.notify();
    }

    // ───────────────────────────── keys ─────────────────────────────

    /// Keys while the app settings are open. True if used; the rest is typed, or for the shell.
    pub fn app_settings_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.setting_rows(cx);
        let row = rows.get(self.app.row).cloned();
        cx.notify();
        match (&self.app.edit, row.clone()) {
            (Some(Edit::Key(_)), Some(Row::Key(a, ..))) => {
                match key {
                    "escape" => self.app.edit = None,
                    "backspace" => self.set_key(a, None),
                    k => self.set_key(a, Some(k)),
                }
                return true;
            }
            (Some(Edit::Value(..)), Some(row)) => {
                match key {
                    "enter" | "ctrl-s" => self.save_value(&row, window, cx),
                    "escape" => self.stop_editing(window, cx),
                    _ => return false,
                }
                return true;
            }
            (Some(Edit::Search), _) => {
                match key {
                    "escape" => {
                        self.app.search = None;
                        self.stop_editing(window, cx);
                    }
                    "enter" | "down" => self.stop_editing(window, cx),
                    _ => return false,
                }
                return true;
            }
            _ => {}
        }
        match key {
            "j" | "down" => self.move_setting(1, rows.len()),
            "k" | "up" => self.move_setting(-1, rows.len()),
            "pagedown" => self.move_setting(12, rows.len()),
            "pageup" => self.move_setting(-12, rows.len()),
            "1" | "2" | "3" | "4" | "5" => {
                self.open_section(usize::from(key.as_bytes()[0] - b'1'), window, cx);
            }
            "escape" if self.app.search.is_some() => self.app.search = None,
            "escape" => self.app.open = false,
            "/" if self.app.section == 1 => self.search_shortcuts(window, cx),
            "R" => self.reset_section(cx),
            "backspace" => {
                if let Some(Row::Key(a, ..)) = row {
                    self.set_key(a, None);
                }
            }
            "b" if self.app.section == 3 => self.back_up(window, cx),
            "c" if self.app.section == 3 => self.check_database(window, cx),
            "y" if self.app.section == 3 => self.copy_folder(cx),
            "h" | "left" | "l" | "right" => {
                if let Some(Row::Look(c)) = row {
                    let n = c.options().len();
                    let on = if matches!(key, "h" | "left") { n - 1 } else { 1 };
                    self.set_look(c, (c.chosen() + on) % n, cx);
                }
            }
            "space" | "enter" => {
                if let Some(r) = row {
                    self.use_setting(&r, key == "enter", window, cx);
                }
            }
            // `g` and a letter, and `?`.
            _ => return false,
        }
        true
    }

    fn move_setting(&mut self, by: isize, n: usize) {
        self.app.row = self.app.row.saturating_add_signed(by).min(n.saturating_sub(1));
        self.app.scroll.scroll_to_item(self.app.row);
    }

    /// Enter or Space on a row, or a click on its control.
    fn use_setting(&mut self, r: &Row, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        match r {
            Row::Look(c) => self.set_look(*c, (c.chosen() + 1) % c.options().len(), cx),
            Row::Key(..) => self.app.edit = Some(Edit::Key(None)),
            Row::LockAfter | Row::BackupsKeep => self.edit_value(r, window, cx),
            Row::LockNever => {
                let next = if self.app.config.auto_lock().is_some() { "0" } else { "15m" };
                self.set_lock_after(next);
            }
            Row::LockAfterSleep => {
                let on = !self.app.config.security.lock_after_sleep;
                self.app.config.security.lock_after_sleep = on;
                self.saved(self.app.save("security", "lock_after_sleep", toml_edit::value(on)));
            }
            Row::Go(secret) => self.open_security(*secret, window, cx),
            Row::Folder => self.copy_folder(cx),
            Row::Health => self.check_database(window, cx),
            Row::Module(m) if enter => {
                if let Some(i) = self.ws.modules.iter().position(|x| x.module == *m) {
                    self.open_module(i, window, cx);
                    self.open_tab(self.ws.module().views.len(), window, cx);
                }
            }
            Row::Module(m) if can_hide(*m) => {
                let (name, hidden) = (format!("{m:?}"), &mut self.app.config.app.hidden);
                match hidden.iter().position(|h| *h == name) {
                    Some(i) => drop(hidden.remove(i)),
                    None => hidden.push(name),
                }
                let list: toml_edit::Array = hidden.iter().map(String::as_str).collect();
                self.saved(self.app.save("app", "hidden", toml_edit::value(list)));
            }
            Row::Module(_) => self.ws.toast("Tasks always stays on the rail", true),
        }
        cx.notify();
    }

    /// Says so if a change could not be saved. It still holds until the app closes.
    fn saved(&mut self, r: Result<(), String>) {
        if let Err(m) = r {
            self.ws.toast(format!("could not save the setting: {m}"), true);
        }
    }

    fn set_look(&mut self, c: Choice, i: usize, cx: &mut Context<Self>) {
        c.choose(i);
        apply(cx);
        cx.refresh_windows();
        self.saved(self.app.save("app", about(c).0, toml_edit::value(c.options()[i])));
    }

    fn set_key(&mut self, a: Action, key: Option<&str>) {
        let k = key.unwrap_or(keys::usual(a));
        if let Some(what) = keys::taken(a, k) {
            let why = format!("{} is already used for \"{what}\"", keys::shown(k));
            // Going back to the usual key can meet one that took it since.
            if self.app.edit.is_some() {
                self.app.edit = Some(Edit::Key(Some(why)))
            } else {
                self.ws.toast(why, true)
            }
            return;
        }
        keys::choose(a, Some(k));
        self.app.edit = None;
        let value = if k == keys::usual(a) { toml_edit::Item::None } else { toml_edit::value(k) };
        self.saved(self.app.save("keys", &format!("{a:?}"), value));
    }

    fn set_lock_after(&mut self, text: &str) {
        self.app.config.security.auto_lock_after = text.into();
        self.auto_lock = self.app.config.auto_lock();
        self.saved(self.app.save("security", "auto_lock_after", toml_edit::value(text)));
    }

    /// `R`: the defaults of the open section, where that loses nothing but choices made there.
    fn reset_section(&mut self, cx: &mut Context<Self>) {
        match self.app.section {
            0 => Choice::ALL.into_iter().for_each(|c| self.set_look(c, 0, cx)),
            1 => {
                let all = keys::changeable();
                all.iter().for_each(|(a, ..)| keys::choose(*a, None));
                for (a, ..) in all {
                    self.saved(self.app.save("keys", &format!("{a:?}"), toml_edit::Item::None));
                }
                self.ws.toast("every key is back to its usual one", false);
            }
            _ => {}
        }
    }

    // ───────────────────────────── typing ─────────────────────────────

    fn check_value(r: &Row, text: &str) -> Option<String> {
        match r {
            Row::BackupsKeep => check_backups_keep(text).err(),
            _ => check_lock_after(text).err(),
        }
    }

    fn edit_value(&mut self, r: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let text = match r {
            Row::BackupsKeep => self.app.config.data.backups_keep.to_string(),
            _ if self.app.config.auto_lock().is_none() => "15m".into(),
            _ => self.app.config.security.auto_lock_after.clone(),
        };
        let problem = Self::check_value(r, &text);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let row = r.clone();
        self.app._changes = Some(cx.subscribe(&input, move |s, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(Edit::Value(_, problem)) = &mut s.app.edit
            {
                *problem = Self::check_value(&row, &input.read(cx).value());
                cx.notify();
            }
        }));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.app.edit = Some(Edit::Value(input, problem));
    }

    fn save_value(&mut self, r: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Edit::Value(input, None)) = &self.app.edit else { return };
        let text = input.read(cx).value().trim().to_string();
        match r {
            Row::BackupsKeep => {
                if let Ok(n) = check_backups_keep(&text) {
                    self.app.config.data.backups_keep = n;
                    self.saved(self.app.save("data", "backups_keep", toml_edit::value(i64::from(n))));
                }
            }
            _ => self.set_lock_after(&text),
        }
        self.stop_editing(window, cx);
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app.edit = None;
        self.app._changes = None;
        self.focus.focus(window, cx);
    }

    fn search_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = match &self.app.search {
            Some(i) => i.clone(),
            None => cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts")),
        };
        self.app._changes = Some(cx.subscribe(&input, |s, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                s.app.row = 0;
                cx.notify();
            }
        }));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.app.search = Some(input);
        self.app.edit = Some(Edit::Search);
    }

    // ───────────────────────────── doing ─────────────────────────────

    fn open_security(&mut self, secret: Secret, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.ws.modules.iter().position(|m| m.module == Module::Account)
            && let Some(v) = self.ws.modules[i].views.iter().position(|v| v.name() == "Security")
        {
            self.open_module(i, window, cx);
            self.open_tab(v, window, cx);
            let at = Secret::ALL.iter().position(|s| *s == secret).unwrap_or(0);
            self.select(at, cx);
        }
    }

    fn copy_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.app.paths {
            cx.write_to_clipboard(ClipboardItem::new_string(p.data_dir.display().to_string()));
            self.ws.toast("copied the folder's path", false);
        }
    }

    fn back_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slowly("Backing up…", window, cx, |s, _, _| {
            let Some(p) = &s.app.paths else { return };
            match maintenance::backup(p, &s.app.config, Arc::new(SystemClock::new())) {
                Ok(file) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
                    s.app.backups = maintenance::backups(p);
                    s.ws.toast(format!("backed up to {name}"), false);
                }
                Err(e) => s.ws.toast(format!("the backup failed: {e:#}"), true),
            }
        });
    }

    fn check_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slowly("Checking the database…", window, cx, |s, _, _| {
            let r = maintenance::check(s.ws.db()).map_err(|e| format!("{e:#}"));
            match &r {
                Ok(()) => s.ws.toast("the database is whole", false),
                Err(m) => s.ws.toast(m.clone(), true),
            }
            let c = s.ws.clock();
            let at = c.now().to_zoned(c.tz()).strftime("%Y-%m-%d %H:%M").to_string();
            s.app.health = Some((r, at));
        });
    }

    // ───────────────────────────── drawing ─────────────────────────────

    /// The app settings, in place of a module's screens.
    pub fn app_settings_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let at = self.app.section;
        let rows = self.setting_rows(cx);
        let sections = SECTIONS.iter().enumerate().map(|(i, name)| {
            div()
                .id(("section", i))
                .flex()
                .items_center()
                .justify_between()
                .h(ROW)
                .px_4()
                .border_l_2()
                .cursor_pointer()
                .map(|d| {
                    if i == at {
                        d.border_color(accent()).bg(selected())
                    } else {
                        d.border_color(bar()).text_color(dim()).hover(|s| s.text_color(fg()))
                    }
                })
                .child(*name)
                .child(div().font_family(MONO).text_size(px(12.)).text_color(faint()).child((i + 1).to_string()))
                .on_click(cx.listener(move |s, _, window, cx| s.open_section(i, window, cx)))
        });
        let left = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if narrow() { 150. } else { 220. }))
            .h_full()
            .bg(bar())
            .border_r_1()
            .border_color(line())
            .child(div().px_4().py_2().text_size(px(12.)).text_color(dim()).child("App settings"))
            .children(sections)
            .child(div().flex_1())
            .child(
                div()
                    .p_4()
                    .border_t_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .text_color(dim())
                    .child("Which columns a table shows is in each module's own Settings tab."),
            );
        let mut middle: Vec<AnyElement> = vec![];
        let mut group = None;
        for (i, r) in rows.iter().enumerate() {
            let head = match r {
                Row::Key(_, _, m) => Some(modules::ui(m[0]).title()),
                Row::Go(_) => Some("In Me"),
                _ => None,
            };
            let new = head.filter(|_| head != group);
            group = head;
            // One element per row, so that scrolling to a row counts right.
            middle.push(
                div()
                    .children(new.map(|h| {
                        div()
                            .px_4()
                            .py_1()
                            .bg(bar())
                            .border_b_1()
                            .border_color(line())
                            .text_size(px(12.))
                            .text_color(dim())
                            .child(h)
                    }))
                    .child(self.app_row(i, r, cx))
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            middle.push(empty("No shortcut has that in its name"));
        }
        if at == 3 {
            middle.push(self.backup_list().into_any_element());
        }
        let search = self.app.search.as_ref().map(|i| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .px_4()
                .h(ROW)
                .border_b_1()
                .border_color(line())
                .child(icon("search", 15., dim()))
                .child(Input::new(i).appearance(false))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .bg(panel())
            .child(left)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(line())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px_4()
                            .py_2()
                            .border_b_1()
                            .border_color(line())
                            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(SECTIONS[at]))
                            .child(div().flex().gap_2().min_h(px(26.)).children(self.section_buttons(cx))),
                    )
                    .children(search)
                    .child(
                        div()
                            .id("settings")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.app.scroll)
                            .children(middle),
                    ),
            )
            .child(
                div()
                    .w(relative(if narrow() { 0.27 } else { 0.32 }))
                    .h_full()
                    .children(rows.get(self.app.row).map(|r| self.setting_about(r))),
            )
            .into_any_element()
    }

    fn section_buttons(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let b = |id: &'static str, text: &'static str, key: &str, look: Btn| button(id, text, key, look);
        match self.app.section {
            0 => vec![
                b("defaults", "Reset to defaults", "R", Btn::Plain)
                    .on_click(cx.listener(|s, _, _, cx| s.reset_section(cx))),
            ],
            1 => vec![
                b("search-keys", "Search", "/", Btn::Plain)
                    .on_click(cx.listener(|s, _, window, cx| s.search_shortcuts(window, cx))),
                b("reset-keys", "Reset all", "R", Btn::Plain).on_click(cx.listener(|s, _, _, cx| s.reset_section(cx))),
            ],
            2 => vec![
                b("lock-now", "Lock now", "Ctrl+L", Btn::Main)
                    .on_click(cx.listener(|s, _, window, cx| s.lock(false, window, cx))),
            ],
            3 => vec![
                b("check-db", "Check the database", "c", Btn::Plain)
                    .on_click(cx.listener(|s, _, window, cx| s.check_database(window, cx))),
                b("back-up", "Back up now", "b", Btn::Main)
                    .on_click(cx.listener(|s, _, window, cx| s.back_up(window, cx))),
            ],
            _ => vec![],
        }
    }

    fn app_row(&self, i: usize, r: &Row, cx: &mut Context<Self>) -> AnyElement {
        let on = i == self.app.row;
        let (name, note) = self.setting_text(r);
        let edit = self.app.edit.as_ref().filter(|_| on);
        let problem = match edit {
            Some(Edit::Value(_, p) | Edit::Key(p)) => p.clone(),
            _ => None,
        };
        let me = r.clone();
        let small = matches!(r, Row::Key(..) | Row::Module(_));
        div()
            .id(("setting", i))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_4()
            // The control goes below its name where there is no room beside it.
            .when(narrow() && !small, |d| d.flex_col().items_start().gap_2())
            .map(|d| if small { d.min_h(ROW) } else { d.py_3() })
            .border_b_1()
            .border_color(line())
            .map(|d| if on { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().child(name))
                    .when(!small, |d| d.child(div().text_size(px(12.)).text_color(dim()).truncate().child(note)))
                    .children(problem.map(|m| div().text_size(px(12.)).text_color(error()).child(sentence(&m)))),
            )
            .child(self.setting_control(i, r, edit, cx))
            .on_click(cx.listener(move |s, e: &gpui_kit::ClickEvent, window, cx| {
                if s.app.row != i {
                    s.app.edit = None;
                    s.app.row = i;
                }
                if e.click_count() == 2 && s.app.edit.is_none() {
                    s.use_setting(&me, true, window, cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The right end of a row: its value, and how to change it.
    fn setting_control(&self, i: usize, r: &Row, edit: Option<&Edit>, cx: &mut Context<Self>) -> AnyElement {
        let me = r.clone();
        let act = move |s: &mut Self, enter: bool, window: &mut Window, cx: &mut Context<Self>| {
            s.app.row = i;
            s.use_setting(&me, enter, window, cx);
        };
        let value = |t: String| {
            div()
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(line())
                .bg(raised())
                .font_family(MONO)
                .text_size(px(12.))
                .child(t)
        };
        match r {
            Row::Look(c) => {
                let (c, at) = (*c, c.chosen());
                div()
                    .flex()
                    .flex_none()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .children((0..c.options().len()).map(|o| {
                        div()
                            .id(("option", i * 10 + o))
                            .px_2()
                            .py(px(2.))
                            .rounded(px(2.))
                            .cursor_pointer()
                            .map(|d| if o == at { d.bg(accent()).text_color(bg()) } else { d.text_color(dim()) })
                            .child(label(c, o))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.app.row = i;
                                s.set_look(c, o, cx);
                            }))
                    }))
                    .into_any_element()
            }
            Row::Key(a, _, m) => {
                let recording = matches!(edit, Some(Edit::Key(_)));
                let others = m.len() - 1;
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .when(others > 0, |d| {
                        let s = if others == 1 { "" } else { "s" };
                        d.child(
                            div().text_size(px(12.)).text_color(faint()).child(format!("and {others} other module{s}")),
                        )
                    })
                    .when(keys::key(*a) != keys::usual(*a), |d| d.child(badge("Changed", Tone::Accent)))
                    .child(
                        value(if recording { "press a key…".into() } else { keys::shown(keys::key(*a)) })
                            .id(("key", i))
                            .cursor_pointer()
                            .when(recording, |d| d.border_color(accent()))
                            .on_click(cx.listener(move |s, _, window, cx| act(s, true, window, cx))),
                    )
                    .into_any_element()
            }
            Row::LockAfter | Row::BackupsKeep => match edit {
                Some(Edit::Value(input, problem)) => div()
                    .w(px(120.))
                    .h(px(28.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if problem.is_some() { error() } else { accent() })
                    .bg(raised())
                    .font_family(MONO)
                    .child(Input::new(input).appearance(false))
                    .into_any_element(),
                _ => value(match r {
                    Row::BackupsKeep => self.app.config.data.backups_keep.to_string(),
                    _ if self.app.config.auto_lock().is_none() => "never".into(),
                    _ => self.app.config.security.auto_lock_after.clone(),
                })
                .id(("value", i))
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, window, cx| act(s, true, window, cx)))
                .into_any_element(),
            },
            Row::LockNever => switch(("switch", i), self.app.config.auto_lock().is_none())
                .on_click(cx.listener(move |s, _, window, cx| act(s, false, window, cx)))
                .into_any_element(),
            Row::LockAfterSleep => switch(("switch", i), self.app.lock_after_sleep())
                .on_click(cx.listener(move |s, _, window, cx| act(s, false, window, cx)))
                .into_any_element(),
            Row::Go(_) => button(("go", i), "Open in Me", "↵", Btn::Plain)
                .on_click(cx.listener(move |s, _, window, cx| act(s, true, window, cx)))
                .into_any_element(),
            Row::Folder => button(("copy-path", i), "Copy path", "y", Btn::Plain)
                .on_click(cx.listener(move |s, _, window, cx| act(s, true, window, cx)))
                .into_any_element(),
            Row::Health => match &self.app.health {
                Some((Ok(()), _)) => badge("Whole", Tone::Ok).into_any_element(),
                Some((Err(_), _)) => badge("Damaged", Tone::Error).into_any_element(),
                None => badge("Not checked yet", Tone::Dim).into_any_element(),
            },
            Row::Module(m) => {
                let columns = me_enter(i, r.clone(), cx);
                let hide = can_hide(*m);
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_4()
                    .child(keycap(format!("g {}", keys::go(*m))))
                    .child(div().w(px(110.)).flex().justify_center().child(if hide {
                        switch(("switch", i), self.app.on_rail(*m))
                            .on_click(cx.listener(move |s, _, window, cx| act(s, false, window, cx)))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(dim())
                            .child(icon("lock", 12., dim()))
                            .child("Always shown")
                            .into_any_element()
                    }))
                    .child(columns)
                    .into_any_element()
            }
        }
    }

    fn backup_list(&self) -> Div {
        let all = &self.app.backups;
        let more = all.len().saturating_sub(BACKUPS);
        div()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .text_color(dim())
                    .child("Recent backups")
                    .child(div().font_family(MONO).child(format!("{} stored", all.len()))),
            )
            .children(all.iter().take(BACKUPS).map(|b| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(ROW)
                    .px_4()
                    .border_b_1()
                    .border_color(line())
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(dates(&b.made))
                    .child(div().text_color(dim()).child(size(b.size)))
            }))
            .when(all.is_empty(), |d| d.child(div().p_4().text_color(faint()).child("No backup yet")))
            .when(more > 0, |d| d.child(div().px_4().py_2().text_color(faint()).child(format!("and {more} older"))))
    }

    /// A setting's name, and what it does in a few words.
    fn setting_text(&self, r: &Row) -> (String, String) {
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        match r {
            Row::Look(c) => s(about(*c).1, about(*c).2),
            Row::Key(_, l, m) => {
                let names: Vec<&str> = m.iter().map(|m| modules::ui(*m).title()).collect();
                (sentence(l), format!("Works in {}.", names.join(", ")))
            }
            Row::LockAfter => s("Lock after", "Time without a key or the mouse, such as 15m or 1h."),
            Row::LockNever => s("Never lock by itself", "Stays open until you press Ctrl+L."),
            Row::LockAfterSleep => s("Lock after sleep", "When the computer was asleep or suspended."),
            Row::Go(Secret::Password) => s("Password", "Change what opens the app."),
            Row::Go(_) => s("Two-factor", "A code from your phone, and recovery codes."),
            Row::Folder => {
                let p = self.app.paths.as_ref().map(|p| p.data_dir.display().to_string());
                ("Data folder".into(), p.unwrap_or_default())
            }
            Row::BackupsKeep => s("Backups to keep", "A new backup removes the oldest past this number."),
            Row::Health => (
                "Database".into(),
                match &self.app.health {
                    Some((Ok(()), at)) => format!("Checked {}", dates(at)),
                    Some((Err(m), _)) => sentence(m),
                    None => "Reads all of it and looks for damage.".into(),
                },
            ),
            Row::Module(m) => s(
                modules::ui(*m).title(),
                if can_hide(*m) {
                    "Hiding a module only takes its icon off the rail. Its records stay, and its key still opens it."
                } else {
                    "Always on the rail, so there is a module to start from."
                },
            ),
        }
    }

    /// The right panel: the selected setting, its saved value and its default.
    fn setting_about(&self, r: &Row) -> AnyElement {
        let (name, note) = self.setting_text(r);
        let c = &self.app.config;
        let yes = |b: bool| if b { "On" } else { "Off" }.to_string();
        let lines: Vec<(&str, String)> = match r {
            Row::Look(c) => vec![("Saved", label(*c, c.chosen())), ("Default", label(*c, 0))],
            Row::Key(a, ..) => {
                vec![("Key", keys::shown(keys::key(*a))), ("Usual key", keys::shown(keys::usual(*a)))]
            }
            Row::LockAfter | Row::LockNever => {
                let saved = if c.auto_lock().is_none() { "never" } else { &c.security.auto_lock_after };
                vec![("Saved", saved.to_string()), ("Default", "15m".into())]
            }
            Row::LockAfterSleep => vec![("Saved", yes(self.app.lock_after_sleep())), ("Default", "On".into())],
            Row::BackupsKeep => vec![
                ("Saved", c.data.backups_keep.to_string()),
                ("Default", "14".into()),
                ("Stored now", size(self.app.backups.iter().map(|b| b.size).sum())),
            ],
            Row::Module(m) => {
                let place = self.ws.modules.iter().position(|x| x.module == *m).map_or(0, |i| i + 1);
                vec![
                    ("On the rail", yes(self.app.on_rail(*m))),
                    ("Place", place.to_string()),
                    ("Key", format!("g {}", keys::go(*m))),
                ]
            }
            Row::Go(_) | Row::Folder | Row::Health => vec![],
        };
        let hint = match r {
            Row::Key(..) => "Enter, then the new key. Backspace gives back the usual one.",
            Row::Look(_) => "h and l change it.",
            Row::Module(_) => "Space shows or hides it. Enter opens its columns.",
            _ => "",
        };
        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().text_color(dim()).child(note)),
            )
            .when(!lines.is_empty(), |d| {
                d.child(div().rounded(px(4.)).border_1().border_color(line()).bg(raised()).children(
                    lines.into_iter().map(|(k, v)| {
                        div()
                            .flex()
                            .justify_between()
                            .px_3()
                            .py(px(6.))
                            .text_size(px(12.))
                            .child(div().text_color(dim()).child(k.to_string()))
                            .child(div().font_family(MONO).child(v))
                    }),
                ))
            })
            .when(!hint.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(faint()).child(hint)))
            .into_any_element()
    }

    /// The status bar under the app settings.
    pub fn app_settings_status(&self) -> Div {
        let (text, color) = match (&self.busy, &self.ws.toast) {
            (Some(b), _) => (b.to_string(), accent()),
            (_, Some((m, e, _))) => (sentence(m), if *e { error() } else { ok() }),
            _ => (format!("App settings · {}", SECTIONS[self.app.section]), dim()),
        };
        let hints: &[(&str, &str)] = match (&self.app.edit, self.app.section) {
            (Some(Edit::Key(_)), _) => &[("backspace", "usual key"), ("escape", "cancel")],
            (Some(Edit::Value(..)), _) => &[("enter", "save"), ("escape", "cancel")],
            (Some(Edit::Search), _) => &[("enter", "to the list"), ("escape", "clear")],
            (_, 0) => &[("1 – 5", "section"), ("j/k", "move"), ("h/l", "change"), ("R", "defaults")],
            (_, 1) => &[("j/k", "move"), ("enter", "change"), ("backspace", "usual key"), ("/", "search")],
            (_, 3) => &[("b", "back up"), ("c", "check"), ("j/k", "move"), ("1 – 5", "section")],
            (_, 4) => &[("space", "show or hide"), ("enter", "columns"), ("j/k", "move")],
            _ => &[("enter", "change"), ("j/k", "move"), ("1 – 5", "section"), ("escape", "close")],
        };
        status_bar(text, color, hints)
    }
}

/// The link from a module's row to its columns.
fn me_enter(i: usize, r: Row, cx: &mut Context<Shell>) -> Stateful<Div> {
    div()
        .id(("columns", i))
        .text_size(px(12.))
        .text_color(accent())
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .child("Columns")
        .on_click(cx.listener(move |s, _, window, cx| {
            s.app.row = i;
            s.use_setting(&r, true, window, cx);
        }))
}
