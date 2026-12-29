//! Which key does what. The only place that ties the engine's actions to keys; the same key can
//! mean different actions in different views, but a view never offers two actions on one key.

use std::sync::{PoisonError, RwLock};

use gpui_kit::Keystroke;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;

/// The name of a pressed key as used all over the app: the typed character (`c`, `C`, `?`),
/// or a word (`enter`, `space`, `up`), with `ctrl-` or `alt-` in front.
pub fn name(k: &Keystroke) -> String {
    let m = k.modifiers;
    let word = k.key.chars().count() > 1;
    let base = match &k.key_char {
        Some(c) if !word && !m.control && !m.alt && !m.platform && c.chars().count() == 1 => c.clone(),
        _ if !word && m.shift && !m.control && !m.alt => k.key.to_uppercase(),
        _ => k.key.clone(),
    };
    let mut s = String::new();
    if m.control || m.platform {
        s.push_str("ctrl-");
    }
    if m.alt {
        s.push_str("alt-");
    }
    if m.shift && word {
        s.push_str("shift-");
    }
    s + if base == " " { "space" } else { &base }
}

/// Keys the user chose instead of the usual ones, for the whole app.
static CHOSEN: RwLock<Vec<(Action, &'static str)>> = RwLock::new(vec![]);

/// The key for an action, as [`name`] gives it; empty if it has none and is only in the
/// command palette.
pub fn key(a: Action) -> &'static str {
    let chosen = CHOSEN.read().unwrap_or_else(PoisonError::into_inner);
    chosen.iter().find(|(x, _)| *x == a).map_or_else(|| usual(a), |(_, k)| k)
}

/// Gives an action another key, or its usual one back. Ask [`taken`] first.
pub fn choose(a: Action, key: Option<&str>) {
    let mut chosen = CHOSEN.write().unwrap_or_else(PoisonError::into_inner);
    chosen.retain(|(x, _)| *x != a);
    if let Some(k) = key.filter(|k| *k != usual(a)) {
        // There are only so many keys a user will choose, so this never grows much.
        chosen.push((a, String::leak(k.to_string())));
    }
}

/// Every action a user can give another key, with its label and the modules that offer it, by
/// the first of these. The ones that mean the same in every table keep their key.
pub fn changeable() -> Vec<(Action, &'static str, Vec<Module>)> {
    let mut out: Vec<(Action, &'static str, Vec<Module>)> = vec![];
    for m in idazmahai_engine::modules::all() {
        for (a, label) in m.views.iter().flat_map(|v| v.actions()) {
            if EVERY_TABLE.contains(&a) || a == Action::Open || usual(a).is_empty() {
                continue;
            }
            match out.iter_mut().find(|(x, ..)| *x == a) {
                Some((_, _, all)) if !all.contains(&m.module) => all.push(m.module),
                Some(_) => {}
                None => out.push((a, label, vec![m.module])),
            }
        }
    }
    out
}

/// Actions with the same key in every table.
pub const EVERY_TABLE: [Action; 7] =
    [Action::New, Action::Edit, Action::Trash, Action::UndoTrash, Action::Archive, Action::Unarchive, Action::Filter];

/// What `k` already does where `a` is offered, so that it can't be the key for `a`.
pub fn taken(a: Action, k: &str) -> Option<String> {
    let fixed = [("enter", "open"), ("tab", "next"), ("shift-tab", "back"), ("left", "previous tab")]
        .into_iter()
        .chain([("right", "next tab"), ("up", "previous row"), ("down", "next row"), ("home", "first row")])
        .chain([("end", "last row"), ("pageup", "page up"), ("pagedown", "page down"), ("backspace", "reset")])
        .chain(TABLE.iter().chain(ANYWHERE).copied());
    if let Some((_, what)) = fixed.into_iter().find(|(t, _)| *t == k) {
        return Some(what.to_string());
    }
    if matches!(k.as_bytes(), [b'1'..=b'9']) {
        return Some("open an attached list".into());
    }
    for m in idazmahai_engine::modules::all() {
        for v in &m.views {
            let offered = v.actions();
            let calendar = [("t", "go to this week"), ("w", "whole day")];
            if let Some((_, what)) = calendar.into_iter().find(|(t, _)| *t == k)
                && v.week().is_some()
                && offered.iter().any(|(x, _)| *x == a)
            {
                return Some(what.into());
            }
            // Contacts and links are copied with keys of their own.
            let copies = matches!((v.name(), k), ("Contacts", "y" | "c") | ("Links", "y"));
            if m.module == Module::Account && copies && offered.iter().any(|(x, _)| *x == a) {
                return Some("copy".into());
            }
            if offered.iter().any(|(x, _)| *x == a)
                && let Some((_, label)) = offered.iter().find(|(x, _)| *x != a && key(*x) == k)
            {
                return Some(label.to_string());
            }
        }
    }
    None
}

/// The key an action has unless the user chose another.
pub const fn usual(a: Action) -> &'static str {
    use Action::*;
    match a {
        New => "n",
        Edit | ToggleIntegration => "e",
        Open => "enter",
        Trash => "d",
        UndoTrash => "u",
        Archive => "z",
        Unarchive => "Z",
        Filter => "f",
        Sync | Reinstate | Resume | Restore => "r",
        Complete | LogCooked | NewRecoveryCodes => "c",
        Cancel => "C",
        Abandon | Reject | Excuse | UseUp | ClearPicks => "x",
        MarkReviewed | Reschedule | MarkReady | MarkReturned => "R",
        MarkAttended | Accept => "a",
        UnmarkAttended | Acquire => "A",
        Start | PickEpisodes => "s",
        Wait | Withdraw | UseForWeather => "W",
        Reopen => "O",
        Duplicate | Apply | ChangePassword | SetPeriods => "p",
        Reverse | Unexcuse | UndoUseUp | RevokeKey => "X",
        RecordOpeningBalance | UndoBuy => "B",
        RecordPayment | RecordOffer => "$",
        Pause => "P",
        ConvertTrial | Revive | CycleMatches => "v",
        BackToResearch | BackToNeeded | Buy => "b",
        NextStage => ">",
        Decline | DeleteForever => "D",
        RecordFeedback => "F",
        EndPosition => "E",
        Submit | StartRun => "S",
        Unsubmit | UncheckLast | UndoReturn => "U",
        Extend | MoreServings | UnskipDate => "+",
        Grade => "%",
        MakeTask | OpenTrailer | ToggleUnits | EnableTwoFactor | TestKey => "t",
        StopRepeating => "Q",
        MarkNotNeeded => "N",
        FewerServings | RemoveLastViewing | SkipDate => "-",
        ResetServings => "=",
        CheckNext | PickStat => "space",
        LogWatched => "L",
        DisableTwoFactor => "T",
        NewRecoveryKey => "K",
        SetKey => "K",
        OpenInModule => "J",
    }
}

/// How a key is written in hints: `Space`, `Ctrl+S`, `c`.
pub fn shown(key: &str) -> String {
    let mut out = String::new();
    let mut rest = key;
    for (p, s) in [("ctrl-", "Ctrl+"), ("alt-", "Alt+"), ("shift-", "Shift+")] {
        if let Some(r) = rest.strip_prefix(p) {
            out.push_str(s);
            rest = r;
        }
    }
    out + &match rest {
        "enter" => "↵".into(),
        "escape" => "Esc".into(),
        r if r.contains('/') => r.to_string(),
        r if chord(key) || r.chars().count() > 1 => crate::widgets::sentence(r),
        r => r.to_string(),
    }
}

fn chord(key: &str) -> bool {
    key.starts_with("ctrl-") || key.starts_with("alt-")
}

/// The action that `key` runs, out of the ones a view offers.
pub fn action(offered: &[(Action, &'static str)], pressed: &str) -> Option<Action> {
    offered.iter().map(|(a, _)| *a).find(|a| key(*a) == pressed)
}

/// The key after `g` that opens a module.
pub const fn go(m: Module) -> &'static str {
    match m {
        Module::Notifications => "n",
        Module::Tasks => "t",
        Module::Events => "e",
        Module::Finance => "m",
        Module::Career => "c",
        Module::College => "s",
        Module::Nutrition => "f",
        Module::Wikis => "w",
        Module::Checklists => "l",
        Module::Inventory => "i",
        Module::Feeds => "r",
        Module::Account => "p",
    }
}

/// Keys that work in every table, so no view's action may use them.
pub const TABLE: &[(&str, &str)] = &[
    ("j", "next row"),
    ("k", "previous row"),
    ("h", "previous tab"),
    ("l", "next tab"),
    ("G", "last row"),
    ("g", "then g: first row"),
    ("n", "new"),
    ("e", "edit"),
    ("d", "move to the trash"),
    ("u", "undo a trash"),
    ("z", "archive"),
    ("Z", "take out of the archive"),
    ("H", "show or hide archived"),
    ("/", "search"),
    ("f", "filter by status"),
    ("o", "sort by the next column"),
    ("1 – 9", "open an attached list"),
    ("?", "all keys"),
];

/// Keys that work everywhere once unlocked.
pub const ANYWHERE: &[(&str, &str)] = &[
    ("ctrl-k", "commands"),
    ("g ,", "app settings"),
    ("ctrl-l", "lock"),
    ("ctrl-q", "quit"),
    ("f11", "full screen"),
    ("escape", "close, go back"),
];

/// Keys that work in a form.
pub const FORM: &[(&str, &str)] = &[
    ("tab", "next field"),
    ("shift-tab", "previous field"),
    ("ctrl-s", "save"),
    ("↑ ↓", "the day, or the list"),
    ("PgUp PgDn", "the month"),
    ("escape", "close"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// In every view, each offered action has a key of its own that isn't a table key.
    #[test]
    fn no_view_uses_a_key_twice() {
        let shared = ["n", "e", "d", "u", "z", "Z", "f"];
        for m in idazmahai_engine::modules::all() {
            for v in &m.views {
                let mut keys: Vec<&str> = v.actions().iter().map(|(a, _)| key(*a)).filter(|k| !k.is_empty()).collect();
                let n = keys.len();
                for k in &keys {
                    let taken = TABLE.iter().any(|(t, _)| t == k) && !shared.contains(k);
                    assert!(!taken, "{} · {}: {k} belongs to every table", m.name, v.name());
                }
                keys.sort_unstable();
                keys.dedup();
                assert_eq!(keys.len(), n, "{} · {}: {:?}", m.name, v.name(), v.actions());
            }
        }
    }

    #[test]
    fn keys_have_one_name() {
        let k = |s: &'static str| name(&Keystroke::parse(s).unwrap());
        assert_eq!(k("ctrl-s"), "ctrl-s");
        assert_eq!(k("shift-c"), "C");
        assert_eq!(k("space"), "space");
        assert_eq!(k("shift-tab"), "shift-tab");
        assert_eq!(shown("ctrl-s"), "Ctrl+S");
        assert_eq!(shown("C"), "C");
        assert_eq!(shown("shift-tab"), "Shift+Tab");
        assert_eq!(shown("j/k"), "j/k");
    }
}
