//! Named actions: everything a user can do to a record or a view, without saying how it is
//! triggered. A key, a button and a menu entry all run the same [`Action`] through
//! [`crate::workspace::Workspace::run`]; which key means what is up to the interface.
//!
//! Each view lists the actions it offers, with a label that fits it, in
//! [`crate::screen::View::actions_for`].

/// Something the user can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    // Any record.
    /// Create a record (or ask what to add).
    New,
    /// Edit the selected record.
    Edit,
    /// Open the selected record.
    Open,
    /// Move the selected record to the trash.
    Trash,
    /// Take back the last trash (for 30 seconds).
    UndoTrash,
    /// Hide the selected record from lists.
    Archive,
    /// Show the selected record in lists again.
    Unarchive,
    /// Limit the list to one status (the interface asks which).
    Filter,
    /// Fetch the view's feed now.
    Sync,

    // Shared by several modules.
    /// Finish it.
    Complete,
    /// Call it off.
    Cancel,
    /// Take a cancellation back.
    Reinstate,
    /// Continue after a pause.
    Resume,
    /// Give up on it.
    Abandon,
    /// Mark it reviewed and set the next review.
    MarkReviewed,
    /// Mark an event or session attended.
    MarkAttended,
    /// Take "attended" back.
    UnmarkAttended,

    // Tasks.
    /// Start a task.
    Start,
    /// Wait for someone or something.
    Wait,
    /// Reopen a finished task as a new one.
    Reopen,
    /// Copy a task.
    Duplicate,

    // Events.
    /// Move an event.
    Reschedule,

    // Money.
    /// Reverse a completed transaction.
    Reverse,
    /// Record an account's opening balance.
    RecordOpeningBalance,
    /// Record a subscription payment.
    RecordPayment,
    /// Pause a subscription.
    Pause,
    /// Turn a trial into a paid subscription.
    ConvertTrial,

    // Career.
    /// A prospect is ready to apply to.
    MarkReady,
    /// Back to researching a prospect.
    BackToResearch,
    /// Apply to a prospect.
    Apply,
    /// Bring back an abandoned prospect.
    Revive,
    /// Move an application to its next stage.
    NextStage,
    /// Record an offer.
    RecordOffer,
    /// Accept an offer.
    Accept,
    /// Decline an offer.
    Decline,
    /// The application was rejected.
    Reject,
    /// Withdraw an application.
    Withdraw,
    /// Record when feedback came.
    RecordFeedback,
    /// End a position.
    EndPosition,

    // School.
    /// Submit an assignment.
    Submit,
    /// Take a submission back.
    Unsubmit,
    /// Excuse an assignment.
    Excuse,
    /// Take an excuse back.
    Unexcuse,
    /// Extend an assignment's due date.
    Extend,
    /// Grade an assignment.
    Grade,
    /// Make a task from an assignment.
    MakeTask,
    /// No more of something that repeats: a task, an event or an assignment.
    StopRepeating,
    /// Leave out one date of something that repeats.
    SkipDate,
    /// Take a skipped date back.
    UnskipDate,
    /// A course requirement was acquired.
    Acquire,
    /// A course requirement isn't needed.
    MarkNotNeeded,
    /// A course requirement is needed after all.
    BackToNeeded,

    // Food.
    /// Scale a recipe up.
    MoreServings,
    /// Scale a recipe down.
    FewerServings,
    /// Show a recipe as written.
    ResetServings,
    /// Log that a recipe was cooked.
    LogCooked,
    /// A grocery was bought (asks when it expires).
    Buy,
    /// Take the last purchase back.
    UndoBuy,
    /// The grocery that expires first is used up.
    UseUp,
    /// Take "used up" back.
    UndoUseUp,

    // Lists.
    /// Start a run of a checklist.
    StartRun,
    /// Check a run's next step.
    CheckNext,
    /// Uncheck a run's last step.
    UncheckLast,

    // Items.
    /// A lent or borrowed item came back.
    MarkReturned,
    /// Take "returned" back.
    UndoReturn,

    // Feeds.
    /// Show all matches, the favourite's or the others'.
    CycleMatches,
    /// Log a viewing of a film.
    LogWatched,
    /// Choose which episodes of a series were watched.
    PickEpisodes,
    /// Open a film's trailer in the browser.
    OpenTrailer,
    /// Remove a film's last viewing.
    RemoveLastViewing,
    /// Switch between °C and °F.
    ToggleUnits,

    // Account.
    /// Change the password.
    ChangePassword,
    /// Turn two-factor on.
    EnableTwoFactor,
    /// Turn two-factor off.
    DisableTwoFactor,
    /// Make new recovery codes.
    NewRecoveryCodes,
    /// Make a new recovery key.
    NewRecoveryKey,
    /// Use a place for the weather.
    UseForWeather,
    /// Set or replace a provider's API key.
    SetKey,
    /// Turn a provider on or off.
    ToggleIntegration,
    /// Test a provider's key and connection.
    TestKey,
    /// Revoke a provider's key.
    RevokeKey,
    /// Restore a trashed record.
    Restore,
    /// Delete a trashed record forever.
    DeleteForever,

    // Statistics and Notifications.
    /// Pick or drop a statistic for the comparison.
    PickStat,
    /// Set the compared periods.
    SetPeriods,
    /// Drop every picked statistic.
    ClearPicks,
    /// Open a notification's record in its own module.
    OpenInModule,
}
