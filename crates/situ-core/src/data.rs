/// Relationship between a declaration, its baseline and the local value.
#[derive(Debug, PartialEq, Eq)]
pub enum Difference {
    /// Repository and local values agree.
    Equal {
        /// Whether the recorded baseline needs to be refreshed.
        repair_base: bool,
    },
    /// No local value or baseline exists.
    Create,
    /// Only the declaration changed.
    RepoUpdate,
    /// Only the local value changed.
    LocalDrift,
    /// Both sides diverged from the baseline.
    Conflict,
    /// A different local value predates management.
    Unbaselined,
}

/// Classifies a declared atom. An explicit null value is not an absent atom.
pub fn compare<T: Eq>(repo: &T, base: Option<&T>, local: Option<&T>) -> Difference {
    use Difference::{Conflict, Create, Equal, LocalDrift, RepoUpdate, Unbaselined};
    if Some(repo) == local {
        return Equal {
            repair_base: base != local,
        };
    }
    match (base, local) {
        (None, None) => Create,
        (None, Some(_)) => Unbaselined,
        (Some(b), _) if Some(b) == local => RepoUpdate,
        (Some(b), _) if b == repo => LocalDrift,
        _ => Conflict,
    }
}

/// Action for an atom removed from its declaration.
#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    /// Retain ownership outside the active scope.
    Freeze,
    /// Relinquish ownership without deleting content.
    Release,
    /// Prune unchanged content.
    Delete,
    /// Refuse to delete locally modified content.
    BlockDrift,
}

/// Called only for an atom that still has an owner and a baseline.
pub fn removal<T: Eq>(scope_active: bool, prune: bool, base: &T, local: Option<&T>) -> Removal {
    if !scope_active {
        Removal::Freeze
    } else if !prune || local.is_none() {
        Removal::Release
    } else if local == Some(base) {
        Removal::Delete
    } else {
        Removal::BlockDrift
    }
}
