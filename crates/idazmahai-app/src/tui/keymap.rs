//! Which key runs which [`Action`], and which key opens which window. The only place that ties
//! the engine's actions to letters. The same letter can mean different actions in different
//! views; a view only ever offers one action per key.

use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;

/// The key for an action, as shown in hints (`Space` for the space bar).
pub const fn key(a: Action) -> &'static str {
    use Action::*;
    match a {
        New => "n",
        Edit | ToggleIntegration => "e",
        Open => "Enter",
        Trash => "d",
        UndoTrash => "u",
        Archive => ":archive",
        Unarchive => ":unarchive",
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
        CheckNext | PickStat => "Space",
        LogWatched => "l",
        DisableTwoFactor => "T",
        NewRecoveryKey => "k",
        SetKey => "K",
        OpenInModule => "J",
    }
}

/// The action that pressing `c` runs, out of the ones a view offers.
pub fn action(offered: &[(Action, &'static str)], c: char) -> Option<Action> {
    let mut buf = [0; 4];
    let k: &str = if c == ' ' { "Space" } else { c.encode_utf8(&mut buf) };
    offered.iter().map(|(a, _)| *a).find(|a| key(*a) == k)
}

/// The key after `g` that opens a module's window.
pub const fn window(m: Module) -> char {
    match m {
        Module::Notifications => 'n',
        Module::Tasks => '1',
        Module::Events => '2',
        Module::Finance => '3',
        Module::Career => '4',
        Module::College => '5',
        Module::Nutrition => '6',
        Module::Wikis => '7',
        Module::Checklists => '8',
        Module::Inventory => '9',
        Module::Feeds => '0',
        Module::Account => 'a',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In every view, each offered action has a key of its own.
    #[test]
    fn no_view_uses_a_key_twice() {
        for m in idazmahai_engine::modules::all() {
            for v in &m.views {
                let mut keys: Vec<&str> = v.actions().iter().map(|(a, _)| key(*a)).collect();
                let n = keys.len();
                keys.sort_unstable();
                keys.dedup();
                assert_eq!(keys.len(), n, "{} · {}: {:?}", m.name, v.name(), v.actions());
            }
        }
    }
}
