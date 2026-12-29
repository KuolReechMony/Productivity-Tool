//! What a module's view provides: columns, rows ([`Item`]s), detail lines, forms and actions.
//! Each module (`modules/*.rs`) implements [`View`] once per sub-view; the
//! [`crate::workspace::Workspace`] does the rest (navigation, sorting, filtering, search, trash).

use idazmahai_core::Id;
use idazmahai_core::time::{Clock, Date, Time};
use idazmahai_store::StoreResult;

use crate::action::Action;
use crate::charts::Chart;
use crate::data::Db;
use crate::form::{END_OF_DAY, Form, Kind, Opt};
use crate::icon::Icon;
use crate::input::{parse_date, parse_datetime};
use crate::limits::Limits;

/// What a view needs to read or write.
pub struct Ctx<'a> {
    /// The database.
    pub db: &'a Db,
    /// The clock.
    pub clock: &'a dyn Clock,
    /// Network access for provider searches (`None` while locked).
    pub net: Option<&'a crate::feeds::call::Net>,
    /// What the user chose in the modules' settings.
    pub options: &'a crate::options::Options,
    /// The background sync, if it runs: slow fetches go there instead of holding up the caller.
    pub worker: Option<&'a crate::feeds::worker::Worker>,
}

/// Semantic colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// Normal text.
    #[default]
    Fg,
    /// Secondary.
    Dim,
    /// Focus, active.
    Accent,
    /// Done, income, live.
    Ok,
    /// Waiting, due soon.
    Warn,
    /// Overdue, expense, failed.
    Error,
    /// The away side of a match (the home side is [`Tone::Accent`]).
    Away,
}

/// A sort key for a cell.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub enum Key {
    /// Empty (sorts last).
    None,
    /// Number.
    Num(f64),
    /// Text (case-insensitive).
    Text(String),
}

/// One table cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// Shown text.
    pub text: String,
    /// Colour.
    pub tone: Tone,
    /// Sort key.
    pub key: Key,
    /// How much of a whole it is (`0.0..=1.0`), drawn as a thin bar under the text.
    pub share: Option<f32>,
    /// A small picture before the text (a club's badge).
    pub picture: Option<Picture>,
}

/// A picture that is ready to draw: none of these needs the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// A nation's flag, by its code (`es`, `gb-eng`): one of the built-in ones.
    Flag(&'static str),
    /// A fetched picture, kept on disk.
    File(std::sync::Arc<std::path::Path>),
}

impl Cell {
    /// Text cell sorted by its text.
    pub fn text(s: impl Into<String>) -> Self {
        let s = s.into();
        Self {
            key: if s.is_empty() { Key::None } else { Key::Text(s.to_lowercase()) },
            text: s,
            tone: Tone::Fg,
            share: None,
            picture: None,
        }
    }
    /// Cell with an explicit sort key.
    pub fn keyed(s: impl Into<String>, key: Key) -> Self {
        Self { text: s.into(), tone: Tone::Fg, key, share: None, picture: None }
    }
    /// Sets the colour.
    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = t;
        self
    }
    /// With a thin bar under the text, `share` of the way full (kept within `0.0..=1.0`).
    pub fn share(mut self, share: f32) -> Self {
        self.share = Some(share.clamp(0., 1.));
        self
    }
    /// With a small picture before the text.
    pub fn picture(mut self, p: Option<Picture>) -> Self {
        self.picture = p;
        self
    }
    /// Dimmed.
    pub fn dim(self) -> Self {
        self.tone(Tone::Dim)
    }
}

/// Suggested column width, in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum W {
    /// Exactly this many characters.
    Fixed(u16),
    /// Takes the remaining space (at least this many).
    Flex(u16),
}

/// Whether a column can be switched off, and what it is until the user chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// Always in the table.
    Always,
    /// In the table unless switched off.
    On,
    /// Not in the table unless switched on.
    Off,
}

/// How a column's cells look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Plain text.
    Text,
    /// A number, lined up on the right.
    Number,
    /// A state, set apart from the text around it.
    Badge,
}

/// A column of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Col {
    /// Header.
    pub name: &'static str,
    /// Width.
    pub width: W,
    /// Whether it can be switched off.
    pub show: Show,
    /// How its cells look.
    pub look: Look,
    /// What it holds, in a sentence, for the module's settings.
    pub about: &'static str,
}

impl Col {
    /// With a sentence on what it holds.
    pub const fn about(mut self, about: &'static str) -> Self {
        self.about = about;
        self
    }
    /// Its cells are numbers.
    pub const fn number(mut self) -> Self {
        self.look = Look::Number;
        self
    }
    /// Its cells are states.
    pub const fn badge(mut self) -> Self {
        self.look = Look::Badge;
        self
    }
}

/// A column that is always in the table.
pub const fn always(name: &'static str, width: W) -> Col {
    Col { name, width, show: Show::Always, look: Look::Text, about: "" }
}

/// A column that can be switched off.
pub const fn on(name: &'static str, width: W) -> Col {
    Col { name, width, show: Show::On, look: Look::Text, about: "" }
}

/// A column that can be switched on.
pub const fn off(name: &'static str, width: W) -> Col {
    Col { name, width, show: Show::Off, look: Look::Text, about: "" }
}

/// Something attached to a record: a tag, a link, a place, another record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    /// Its id.
    pub id: Id,
    /// Its name.
    pub title: String,
    /// What tells it apart: an address, a status. Empty if there is nothing to add.
    pub detail: String,
}

/// A line of a record's details.
#[derive(Debug, Clone, PartialEq)]
pub enum Detail {
    /// Label and value.
    Kv(String, String, Tone),
    /// Icon, label and value.
    IconKv(Icon, String, String, Tone),
    /// A section heading.
    Heading(String),
    /// Plain text (may be multi-line).
    Text(String),
    /// Markdown, rendered with light styling.
    Markdown(String),
    /// Attached things of one kind (`Tags`, `Links`): show how many there are, and list them only
    /// when the user asks. Empty when nothing is attached.
    Attached(&'static str, Vec<Linked>),
    /// Blank line.
    Gap,
    /// One line in pieces of their own colour; `true` makes a piece bold.
    Spans(Vec<(String, Tone, bool)>),
    /// A headline number (the current temperature).
    Big {
        /// The number.
        value: String,
        /// What it is measured in.
        unit: &'static str,
        /// A picture beside it.
        icon: Option<Icon>,
        /// Up to two short lines beside it (condition, feels-like).
        side: Vec<String>,
        /// Colour.
        tone: Tone,
    },
}

/// Shorthand for a [`Detail::Kv`] with normal colour.
pub fn kv(k: impl Into<String>, v: impl Into<String>) -> Detail {
    Detail::Kv(k.into(), v.into(), Tone::Fg)
}

/// One row of a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Record id.
    pub id: Id,
    /// Record type (`Task`), for trash, archive and history.
    pub record: &'static str,
    /// Status glyph and its colour.
    pub glyph: (&'static str, Tone),
    /// Cells, one per column.
    pub cells: Vec<Cell>,
    /// Status name for the filter menu (`Todo`, `Overdue`, …).
    pub status: String,
    /// Title (search, yank, confirmations).
    pub title: String,
    /// Details pane content.
    pub details: Vec<Detail>,
    /// Archived (shown dimmed with `⊘`).
    pub archived: bool,
}

/// One question an action needs answered before it can run.
#[derive(Debug, Clone)]
pub struct Ask {
    /// Prompt label.
    pub label: String,
    /// Input type (a calendar or list picker opens for dates and choices).
    pub kind: Kind,
    /// Options for Choice/Multi.
    pub opts: Vec<Opt>,
    /// Initial text.
    pub prefill: String,
    /// Identifies the question in [`View::answer`].
    pub tag: &'static str,
    /// Hide what is typed (API keys).
    pub masked: bool,
    /// The dates that may be answered.
    pub limits: Limits,
    /// What the button that answers says; empty for a plain "OK".
    pub button: &'static str,
    /// A line under the input (`empty clears it`).
    pub hint: &'static str,
}

impl Ask {
    /// A plain text question.
    pub fn new(label: impl Into<String>, kind: Kind, tag: &'static str) -> Self {
        Self {
            label: label.into(),
            kind,
            opts: vec![],
            prefill: String::new(),
            tag,
            masked: false,
            limits: Limits::any(),
            button: "",
            hint: "",
        }
    }
    /// With this on the button that answers.
    pub fn button(mut self, s: &'static str) -> Self {
        self.button = s;
        self
    }
    /// With a line under the input.
    pub fn hint(mut self, s: &'static str) -> Self {
        self.hint = s;
        self
    }
    /// With initial text.
    pub fn prefill(mut self, s: impl Into<String>) -> Self {
        self.prefill = s.into();
        self
    }
    /// Masked input (for secrets).
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }
    /// What is wrong with `text` as it is typed (`next week` where a number goes), in plain
    /// words. `None` if it reads well or is empty. Dates are held against the question's limits
    /// too; other rules that depend on the record are checked when the answer is given.
    pub fn check(&self, text: &str, clock: &dyn Clock) -> Option<String> {
        crate::form::check_text(self.kind, text, clock).or_else(|| {
            let now = clock.now_civil();
            let at = match self.kind {
                Kind::Date => parse_date(text, now).ok()?.to_datetime(Time::midnight()),
                Kind::DateTime => parse_datetime(text, now, END_OF_DAY).ok()?,
                _ => return None,
            };
            self.limits.problem(self.kind, at, clock)
        })
    }
    /// Limits the dates that may be answered.
    pub fn limits(mut self, l: Limits) -> Self {
        self.limits = l;
        self
    }
    /// Why `day` can't be picked as the answer; `None` if it can (see [`Form::day_problem`]).
    pub fn day_problem(&self, day: Date, clock: &dyn Clock) -> Option<String> {
        matches!(self.kind, Kind::Date | Kind::DateTime)
            .then(|| self.limits.day_problem(self.kind, day, clock))
            .flatten()
    }
    /// With options.
    pub fn opts(mut self, o: Vec<Opt>) -> Self {
        self.opts = o;
        self
    }
}

/// The result of an action or an answer.
pub enum Act {
    /// The view doesn't offer this action.
    Unhandled,
    /// Done; show this message and reload.
    Ok(String),
    /// Failed; show this message.
    Err(String),
    /// Open this form.
    Form(Box<Form>),
    /// Ask a question; the answer goes to [`View::answer`].
    Ask(Ask),
    /// Switch to another sub-view of the same module.
    Sub(usize),
    /// Fetch one feed (`Some`) or all (`None`) now.
    Sync(Option<crate::feeds::call::Source>),
    /// Open a record in its module: sub-view `view` of `module`, the row `id` selected and its
    /// details shown.
    Open {
        /// The module.
        module: idazmahai_core::settings::Module,
        /// The sub-view's name.
        view: &'static str,
        /// The record.
        id: Id,
    },
    /// Something the user must fill in or confirm first.
    Flow(Flow),
    /// Show one secret's state and actions for a moment.
    Peek(Secret),
}

/// What the Security list names. One at a time can be peeked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    /// The password.
    Password,
    /// Two-factor login.
    TwoFactor,
    /// The one-time recovery codes that come with two-factor.
    RecoveryCodes,
    /// The 24-word recovery key.
    RecoveryKey,
}

impl Secret {
    /// Every one, in the order listed.
    pub const ALL: [Secret; 4] = [Secret::Password, Secret::TwoFactor, Secret::RecoveryCodes, Secret::RecoveryKey];
    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Secret::Password => "Password",
            Secret::TwoFactor => "Two-factor",
            Secret::RecoveryCodes => "Recovery codes",
            Secret::RecoveryKey => "Recovery key",
        }
    }
}

/// What a peek at a [`Secret`] shows: facts about it and what can be done, never the secret
/// itself. A recovery key and recovery codes can't be shown again; only replaced.
#[derive(Debug, Clone, PartialEq)]
pub struct Peek {
    /// What is open.
    pub secret: Secret,
    /// Label and value, one line each.
    pub lines: Vec<(&'static str, String)>,
    /// What can be done with it now.
    pub actions: Vec<(Action, &'static str)>,
}

/// Things that need several answers or a confirmation. The interface collects those and then
/// calls the matching method of [`crate::workspace::Workspace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flow {
    /// Change the password (`change_password`).
    ChangePassword,
    /// Turn two-factor on (`begin_two_factor`, `confirm_two_factor`).
    EnableTwoFactor,
    /// Turn two-factor off (`disable_two_factor`).
    DisableTwoFactor,
    /// Make new recovery codes (`new_recovery_codes`).
    NewRecoveryCodes,
    /// Make a new 24-word recovery key (`new_recovery_key`).
    NewRecoveryKey,
    /// Delete a trashed record forever, after a confirmation (`purge`): `(record, id, title)`.
    Purge(&'static str, Id, String),
}

impl Act {
    /// `Ok(msg)` or `Err(plain error)` from a store result.
    pub fn from(r: StoreResult<()>, ok: impl Into<String>) -> Self {
        match r {
            Ok(()) => Act::Ok(ok.into()),
            Err(e) => Act::Err(store_msg(&e)),
        }
    }
}

/// A store error in plain words (domain errors without rule IDs).
pub fn store_msg(e: &idazmahai_store::StoreError) -> String {
    match e {
        idazmahai_store::StoreError::Domain(d) => crate::form::plain(d),
        other => other.to_string(),
    }
}

/// One sub-view of a module.
pub trait View {
    /// Sub-view name (`Open`).
    fn name(&self) -> &'static str;
    /// Every column the table can have, one per cell of an [`Item`]. The user's choice of which to
    /// show is in [`crate::workspace::Workspace::shown_columns`].
    fn columns(&self) -> Vec<Col>;
    /// What the rows are. Sub-views with the same rows (Open, Done, …) give the same name and
    /// share one choice of columns.
    fn rows_name(&self) -> &'static str {
        self.name()
    }
    /// Loads the rows (`archived`: include archived records).
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>>;
    /// The actions this view offers besides the usual ones for records, each with its label.
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![]
    }
    /// What an empty list says.
    fn empty(&self) -> &'static str {
        "nothing here yet"
    }
    /// The form for a new record.
    fn new_form(&self, _cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        Ok(None)
    }
    /// A new record was saved from [`View::new_form`]: anything left to do for it, and a note
    /// for the user if there is something to say.
    fn created(&self, _cx: &Ctx<'_>, _id: Id) -> Option<String> {
        None
    }
    /// The form for editing a record.
    fn edit_form(&self, _cx: &Ctx<'_>, _it: &Item) -> StoreResult<Option<Form>> {
        Ok(None)
    }
    /// Runs an action on the selected row (`it` is `None` when the list is empty).
    fn act(&self, _cx: &Ctx<'_>, _action: Action, _it: Option<&Item>) -> Act {
        Act::Unhandled
    }
    /// The answer to an [`Ask`] this view raised.
    fn answer(&self, _cx: &Ctx<'_>, _tag: &'static str, _it: Option<&Item>, _text: &str) -> Act {
        Act::Unhandled
    }
    /// Opening a row; by default its details are shown.
    fn enter(&self, _cx: &Ctx<'_>, _it: &Item) -> Act {
        Act::Unhandled
    }
    /// Rows are records that can be created, edited, trashed and archived.
    fn lifecycle(&self) -> bool {
        true
    }
    /// Rows have a form to edit them ([`View::edit_form`]).
    fn editable(&self) -> bool {
        self.lifecycle()
    }
    /// Rows are pages shown one at a time through [`View::chart`] (weather days), with the
    /// details always open.
    fn paged(&self) -> bool {
        false
    }
    /// The actions for the selected row. Most views offer the same for every row
    /// ([`View::actions`]); Notifications offers those of the row's own module.
    fn actions_for(&self, _it: Option<&Item>) -> Vec<(Action, &'static str)> {
        self.actions()
    }
    /// The secret a row stands for (Security). Its state and actions stay out of the row and of
    /// [`View::actions_for`]; [`crate::workspace::Workspace::peek`] shows them.
    fn secret(&self, _it: &Item) -> Option<Secret> {
        None
    }
    /// The statistics behind this view, for choosing the compared periods.
    fn stats(&self) -> Option<&crate::stats::Stats> {
        None
    }
    /// The week or weeks this view shows, for moving to another one.
    fn week(&self) -> Option<&crate::modules::events::Week> {
        None
    }
    /// The calendar of everything, if this view is it.
    fn agenda(&self) -> Option<&crate::modules::agenda::Agenda> {
        None
    }
    /// The rows are a list beside [`View::chart`], which shows the selected one (Stats: the
    /// list of statistics beside the comparison).
    fn side_list(&self) -> bool {
        false
    }
    /// Extra text for the list title (Notifications: how many items are left in all).
    fn title_extra(&self) -> Option<String> {
        None
    }
    /// The picture for the selected row, shown instead of the table.
    fn chart(&self, _it: &Item) -> Option<Chart> {
        None
    }
}

/// A module: its name, icon and sub-views.
pub struct ModuleDef {
    /// The core module.
    pub module: idazmahai_core::settings::Module,
    /// Short name (max 6 letters).
    pub name: &'static str,
    /// Fallback icon.
    pub icon: &'static str,
    /// Sub-views, in order.
    pub views: Vec<Box<dyn View>>,
}
