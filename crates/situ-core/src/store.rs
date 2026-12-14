/// Evidence about a pending write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The backend confirmed the write.
    Committed,
    /// The backend confirmed no change.
    NotCommitted,
    /// The backend cannot establish the outcome.
    Unknown,
}
/// Safe next step after an interrupted write.
#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    /// Record the confirmed value.
    RepairBaseline,
    /// Replay the unchanged intent.
    RetrySameId,
    /// Compute a new write against the current state.
    Replan,
    /// Require more evidence before proceeding.
    BlockUnknown,
}

/// An unconfirmed write may still take effect even if authorization has changed.
#[must_use]
pub const fn recover(outcome: Outcome, same_prestate_target_action_auth: bool) -> Recovery {
    match outcome {
        Outcome::Unknown => Recovery::BlockUnknown,
        Outcome::Committed => Recovery::RepairBaseline,
        Outcome::NotCommitted if same_prestate_target_action_auth => Recovery::RetrySameId,
        Outcome::NotCommitted => Recovery::Replan,
    }
}
