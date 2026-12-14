use std::num::NonZeroUsize;

/// Observed state of the requested effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Already converged.
    Ok,
    /// Requires action.
    Pending,
    /// Waiting for activation.
    Activating,
    /// Excluded from this run.
    Skipped,
    /// Cannot proceed.
    Blocked,
}
/// Evidence covering all outstanding dispatches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Previous {
    /// No previous action took effect.
    NotCommitted,
    /// Previous work has finished.
    Settled,
    /// Previous work is still running.
    InFlight,
    /// Evidence is inconclusive.
    #[default]
    Unknown,
}
/// Backend guarantees for uncertain outcomes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Do not replay without evidence.
    #[default]
    Block,
    /// Reusing an operation ID cannot duplicate the effect.
    DedupOpId,
    /// Concurrent attempts are safe.
    OverlapSafe,
}
/// Recovery action justified by inspection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Record success.
    Converged,
    /// Inspect again after outstanding work completes.
    Wait,
    /// Repeat a confirmed non-commit.
    Retry,
    /// Recompute the action against current inputs.
    Replan,
    /// Replay the only outstanding operation using its ID.
    ResendSameId,
    /// Record a new attempt alongside unresolved ones.
    AppendDispatch,
    /// Stop until the outcome can be established.
    BlockUnknown,
}

/// Previous evidence must cover *all* unresolved dispatches. A receipt for only
/// the latest operation does not establish that earlier operations have ended.
#[must_use]
pub const fn recover(
    target: Target,
    previous: Previous,
    same_digests: bool,
    count: NonZeroUsize,
    policy: Policy,
) -> Decision {
    use Decision::{AppendDispatch, BlockUnknown, Converged, Replan, ResendSameId, Retry, Wait};
    match (target, previous) {
        (Target::Skipped | Target::Blocked, _) => BlockUnknown,
        (_, Previous::InFlight) | (Target::Activating, _) => Wait,
        (Target::Ok, Previous::Settled | Previous::NotCommitted) => Converged,
        (Target::Pending, Previous::NotCommitted) if same_digests => Retry,
        (Target::Pending, Previous::NotCommitted | Previous::Settled) => Replan,
        (Target::Pending, Previous::Unknown) if same_digests => match policy {
            Policy::DedupOpId if count.get() == 1 => ResendSameId,
            Policy::OverlapSafe => AppendDispatch,
            _ => BlockUnknown,
        },
        (_, Previous::Unknown) => BlockUnknown,
    }
}

/// Acknowledgement returned by the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// No reliable acknowledgement.
    Unconfirmed,
    /// Accepted but not finished.
    Accepted,
    /// Work has finished.
    Finished,
}
/// Ledger transition following a dispatch.
#[derive(Debug, PartialEq, Eq)]
pub enum AfterApply {
    /// Retain the unresolved intent.
    KeepIntent,
    /// Inspect the target after acknowledgement.
    Verifying {
        /// Whether all dispatched work is known to have finished.
        settled: bool,
    },
}

/// Count includes this dispatch; a deduplicated resend retains its existing ID.
/// Finished on a deduplicating backend means the entire keyed operation ended.
#[must_use]
pub const fn after_apply(reply: Reply, dispatches: NonZeroUsize) -> AfterApply {
    match reply {
        Reply::Unconfirmed => AfterApply::KeepIntent,
        Reply::Accepted => AfterApply::Verifying { settled: false },
        Reply::Finished => AfterApply::Verifying {
            settled: dispatches.get() == 1,
        },
    }
}
