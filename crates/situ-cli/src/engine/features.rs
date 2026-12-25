//! Feature declarations, machine choices, and per-invocation overrides.
use super::{BTreeSet, Deserialize, Ledger, Path, Profile, R, Value, err, json};
use crate::{FeatureFlags, FeatureOp};

#[derive(Default, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Features {
    /// Always enabled. Neither the ledger nor a command can disable these.
    required: BTreeSet<String>,
    /// Enabled unless this machine opts out.
    default: BTreeSet<String>,
    /// Disabled until enabled explicitly or by a profile.
    optional: BTreeSet<String>,
}

impl Features {
    pub(super) fn contains(&self, name: &str) -> bool {
        self.required.contains(name) || self.default.contains(name) || self.optional.contains(name)
    }

    pub(super) fn overlaps(&self) -> bool {
        !self.required.is_disjoint(&self.default)
            || !self.required.is_disjoint(&self.optional)
            || !self.default.is_disjoint(&self.optional)
    }

    fn check(&self, name: &str, enable: bool, path: &Path) -> R<()> {
        if !self.contains(name) {
            return Err(err("E_FEATURE_UNKNOWN", path));
        }
        if !enable && self.required.contains(name) {
            return Err(err("E_FEATURE_REQUIRED", path));
        }
        Ok(())
    }

    pub(super) fn update(&self, ledger: &mut Ledger, op: &FeatureOp, path: &Path) -> R<()> {
        let (names, enable) = match op {
            FeatureOp::Enable { names } => (names, true),
            FeatureOp::Disable { names } => (names, false),
        };
        for name in names {
            self.check(name, enable, path)?;
            // Store only departures from the declaration, never the evaluated profile.
            ledger.enabled_features.remove(name);
            ledger.disabled_features.remove(name);
            if enable && self.optional.contains(name) {
                ledger.enabled_features.insert(name.clone());
            } else if !enable && self.default.contains(name) {
                ledger.disabled_features.insert(name.clone());
            }
        }
        Ok(())
    }

    fn saved(&self, ledger: &Ledger) -> BTreeSet<String> {
        self.required
            .iter()
            .chain(self.default.difference(&ledger.disabled_features))
            .chain(self.optional.intersection(&ledger.enabled_features))
            .cloned()
            .collect()
    }

    pub(super) fn resolve(
        &self,
        ledger: &Ledger,
        profile: Option<&Profile>,
        flags: &FeatureFlags,
        path: &Path,
    ) -> R<BTreeSet<String>> {
        let mut active = self.saved(ledger);
        for name in profile
            .into_iter()
            .flat_map(|p| &p.features)
            .chain(&flags.enable)
        {
            self.check(name, true, path)?;
            active.insert(name.clone());
        }
        for name in &flags.disable {
            self.check(name, false, path)?;
            if flags.enable.contains(name) {
                return Err(err("E_FEATURE_CONFLICT", path));
            }
            active.remove(name);
        }
        Ok(active)
    }

    pub(super) fn report(&self, ledger: &Ledger, effective: &BTreeSet<String>) -> Value {
        json!({
            "required": self.required,
            "default": self.default,
            "optional": self.optional,
            "enabled": self.saved(ledger),
            "disabled": self.default.intersection(&ledger.disabled_features).collect::<Vec<_>>(),
            "effective": effective,
        })
    }
}
