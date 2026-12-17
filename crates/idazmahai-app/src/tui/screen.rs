//! What a module screen provides to the app: columns, rows ([`Item`]s), detail lines, forms
//! and actions. Each module (`tui/modules/*.rs`) implements [`View`] once per sub-view; the
//! app does the rest (navigation, sorting, filtering, search, trash, rendering).

use idazmahai_core::Id;
use idazmahai_core::time::Clock;
use idazmahai_store::StoreResult;

use super::form::{Form, Kind, Opt};
use crate::data::Db;

/// What a view needs to read or write.
pub struct Ctx<'a> {
    /// The database.
    pub db: &'a Db,
    /// The clock.
    pub clock: &'a dyn Clock,
    /// Network access for provider searches (`None` while locked).
    pub net: Option<&'a crate::feeds::call::Net>,
    /// Use Nerd Font glyphs (`ui.nerd_font`); plain Unicode otherwise.
    pub nerd_font: bool,
}

/// A drawing that replaces the table in the main pane (the weather graph). It gets the inner
/// area of the list block and draws straight into the buffer.
pub trait Canvas {
    /// Draws into `area`.
    fn draw(&self, area: ratatui::layout::Rect, buf: &mut ratatui::buffer::Buffer);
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
}

impl Cell {
    /// Text cell sorted by its text.
    pub fn text(s: impl Into<String>) -> Self {
        let s = s.into();
        Self { key: if s.is_empty() { Key::None } else { Key::Text(s.to_lowercase()) }, text: s, tone: Tone::Fg }
    }
    /// Cell with an explicit sort key.
    pub fn keyed(s: impl Into<String>, key: Key) -> Self {
        Self { text: s.into(), tone: Tone::Fg, key }
    }
    /// Sets the colour.
    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = t;
        self
    }
    /// Dimmed.
    pub fn dim(self) -> Self {
        self.tone(Tone::Dim)
    }
}

/// Column width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum W {
    /// Exactly this many columns.
    Fixed(u16),
    /// Takes the remaining space (at least this many).
    Flex(u16),
}

/// A column of a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Col {
    /// Header.
    pub name: &'static str,
    /// Width.
    pub width: W,
    /// Hidden when the list is narrower than this.
    pub min_list_width: u16,
}

/// Shorthand for a [`Col`].
pub const fn col(name: &'static str, width: W, min_list_width: u16) -> Col {
    Col { name, width, min_list_width }
}

/// A line of the Details pane.
#[derive(Debug, Clone, PartialEq)]
pub enum Detail {
    /// Label and value.
    Kv(String, String, Tone),
    /// A section heading.
    Heading(String),
    /// Plain text (may be multi-line).
    Text(String),
    /// Markdown, rendered with light styling.
    Markdown(String),
    /// Blank line.
    Gap,
    /// One line in pieces of their own colour; `true` makes a piece bold.
    Spans(Vec<(String, Tone, bool)>),
    /// A headline number in 3-row block digits (the current temperature) with up to three short
    /// lines beside it (unit, condition, feels-like). Characters other than digits, `-` and `.`
    /// fall back to bold text.
    Big(String, Vec<String>, Tone),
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

/// A question asked on the command line.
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
    /// Show `•` instead of the text (API keys).
    pub masked: bool,
}

impl Ask {
    /// A plain text question.
    pub fn new(label: impl Into<String>, kind: Kind, tag: &'static str) -> Self {
        Self { label: label.into(), kind, opts: vec![], prefill: String::new(), tag, masked: false }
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
    /// With options.
    pub fn opts(mut self, o: Vec<Opt>) -> Self {
        self.opts = o;
        self
    }
}

/// The result of a key or an answer.
pub enum Act {
    /// The view doesn't use this key.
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
    /// A flow only the app can run.
    App(AppCmd),
}

/// Flows that need the app's state (the data key, the account).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCmd {
    /// Change the password.
    Passwd,
    /// Turn two-factor on (shows the QR code, then recovery codes).
    EnableTotp,
    /// Turn two-factor off.
    DisableTotp,
    /// Make new recovery codes (needs an authenticator code).
    RecoveryCodes,
    /// Make a new 24-word recovery key.
    RecoveryKey,
    /// Purge a trashed record after confirmation: `(record, id, title)`.
    Purge(&'static str, Id, String),
    /// Sync one feed (`Some`) or all (`None`) now (in the background when the worker runs).
    Sync(Option<crate::feeds::call::Source>),
    /// Open a record in its module: the window of `module`, its sub-view `view`, the row `id`
    /// selected and its details shown.
    Open {
        /// The window.
        module: idazmahai_core::settings::Module,
        /// The sub-view's name.
        view: &'static str,
        /// The record.
        id: Id,
    },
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
        idazmahai_store::StoreError::Domain(d) => super::form::plain(d),
        other => other.to_string(),
    }
}

/// One sub-view of a module.
pub trait View {
    /// Sub-view name (`Open`).
    fn name(&self) -> &'static str;
    /// Columns after the line number and glyph.
    fn columns(&self) -> Vec<Col>;
    /// Loads the rows (`archived`: include archived records).
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>>;
    /// Module-specific key hints: `(key, action)`.
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        vec![]
    }
    /// Hint for an empty list.
    fn empty(&self) -> &'static str {
        "nothing here yet"
    }
    /// The form for `n`.
    fn new_form(&self, _cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        Ok(None)
    }
    /// The form for `e`.
    fn edit_form(&self, _cx: &Ctx<'_>, _it: &Item) -> StoreResult<Option<Form>> {
        Ok(None)
    }
    /// A module key on the selected row (`it` is `None` when the list is empty).
    fn act(&self, _cx: &Ctx<'_>, _key: char, _it: Option<&Item>) -> Act {
        Act::Unhandled
    }
    /// The answer to an [`Ask`] this view raised.
    fn answer(&self, _cx: &Ctx<'_>, _tag: &'static str, _it: Option<&Item>, _text: &str) -> Act {
        Act::Unhandled
    }
    /// `Enter` on a row; default opens Details.
    fn enter(&self, _cx: &Ctx<'_>, _it: &Item) -> Act {
        Act::Unhandled
    }
    /// Rows can be trashed (`d`) and archived (`a`/`A` when not used by the module).
    fn lifecycle(&self) -> bool {
        true
    }
    /// Rows are pages shown one at a time through [`View::canvas`] (weather days): `h` / `l`
    /// and `←` / `→` move between them, and the Details pane is always open.
    fn paged(&self) -> bool {
        false
    }
    /// The keys for the selected row, shown on the status line. Most views have the same keys
    /// for every row ([`View::keys`]); Notifications shows the row's own module's keys.
    fn keys_for(&self, _it: Option<&Item>) -> Vec<(&'static str, &'static str)> {
        self.keys()
    }
    /// The rows are listed in the right pane and the main pane shows [`View::canvas`] for the
    /// selected row (Stats: the list of statistics beside the comparison).
    fn side_list(&self) -> bool {
        false
    }
    /// Extra text for the list title (Notifications: how many items are left in all).
    fn title_extra(&self) -> Option<String> {
        None
    }
    /// The drawing for the selected row, shown instead of the table.
    fn canvas(&self, _it: &Item) -> Option<std::rc::Rc<dyn Canvas>> {
        None
    }
}

/// A module: its rail entry and sub-views.
pub struct ModuleDef {
    /// The core module.
    pub module: idazmahai_core::settings::Module,
    /// Window number key (`1`…`9`, `0`; `a` for Account).
    pub key: char,
    /// Rail name (max 6 letters).
    pub name: &'static str,
    /// Fallback icon.
    pub icon: &'static str,
    /// Sub-views (`[` / `]`).
    pub views: Vec<Box<dyn View>>,
}
