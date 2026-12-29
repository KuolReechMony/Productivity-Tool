//! Which key does what. The only place that ties the engine's actions to keys; the same key can
//! mean different actions in different views, but a view never offers two actions on one key.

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

/// The key for an action, as [`name`] gives it; empty if it has none and is only in the
/// command palette.
pub const fn key(a: Action) -> &'static str {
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
        Abandon | Reject | Excuse | ClearPicks => "x",
        MarkReviewed | Reschedule | MarkReady | MarkReturned => "R",
        MarkAttended | Accept => "a",
        UnmarkAttended | Acquire => "A",
        Start => "s",
        Wait | Withdraw | UseForWeather => "W",
        Reopen => "O",
        Duplicate | Apply | ChangePassword | SetPeriods => "p",
        Reverse | Unexcuse | RevokeKey => "X",
        RecordOpeningBalance => "B",
        RecordPayment | RecordOffer => "$",
        Pause => "P",
        ConvertTrial | Revive | CycleMatches => "v",
        BackToResearch | BackToNeeded => "b",
        NextStage => ">",
        Decline | DeleteForever => "D",
        RecordFeedback => "F",
        EndPosition => "E",
        Submit | StartRun => "S",
        Unsubmit | UncheckLast | UndoReturn => "U",
        Extend | MoreServings => "+",
        Grade => "%",
        MakeTask | ToggleUnits | EnableTwoFactor | TestKey => "t",
        MarkNotNeeded => "N",
        FewerServings | RemoveLastViewing => "-",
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
    ("g", "g g first row, g and a letter: a module"),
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
    ("1", "1 to 9: open that attached list"),
    ("?", "all keys"),
];

/// Keys that work everywhere once unlocked.
pub const ANYWHERE: &[(&str, &str)] =
    &[("ctrl-k", "commands"), ("ctrl-l", "lock"), ("ctrl-q", "quit"), ("escape", "close, go back")];

/// Keys that work in a form.
pub const FORM: &[(&str, &str)] = &[
    ("tab", "next field"),
    ("shift-tab", "previous field"),
    ("ctrl-s", "save"),
    ("up", "up and down: the day, or the list"),
    ("pageup", "PageUp and PageDown: the month"),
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
        let k = |s: &str| name(&Keystroke::parse(s).unwrap());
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
