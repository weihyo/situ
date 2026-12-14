use super::{Format, Selector, edit, fingerprint};
use anyhow::{Result, ensure};
use serde_json::Value;

/// An exact managed atom. Absence is distinct from a present JSON null.
/// Neither the approval nor the preimage includes unrelated document bytes.
#[derive(Debug)]
pub struct FieldEdit {
    /// Path to the field.
    pub path: Vec<String>,
    /// Approved fingerprint of the previous value.
    pub expected: blake3::Hash,
    /// Replacement value, or absence to delete the field.
    pub desired: Option<Value>,
}

/// Render a single publication from the latest document under the caller's lock.
/// Returns no partial document on failure. This is not a path or ownership check.
///
/// # Errors
/// Fails on conflicting paths, changed preimages or invalid document edits.
pub fn render_fields(format: Format, current: &str, edits: &[FieldEdit]) -> Result<String> {
    ensure!(
        format != Format::Text && !edits.is_empty(),
        "invalid field transaction"
    );
    let mut paths: Vec<_> = edits.iter().map(|e| &e.path).collect();
    paths.sort_unstable();
    ensure!(
        paths
            .iter()
            .all(|p| !p.is_empty() && p.iter().all(|k| !k.is_empty())),
        "empty field path"
    );
    ensure!(
        paths.windows(2).all(|w| !w[1].starts_with(w[0])),
        "overlapping field claims"
    );
    let mut staged = current.to_owned();
    for op in edits {
        let selector = Selector::Field(op.path.clone());
        let (old, next, _) = edit(format, &staged, &selector, Some(&op.desired), None, false)?;
        ensure!(
            fingerprint(&old) == op.expected.to_hex().as_str(),
            "stale managed field"
        );
        staged = next;
    }
    for op in edits {
        let selector = Selector::Field(op.path.clone());
        let (observed, _, _) = edit(format, &staged, &selector, None, None, false)?;
        ensure!(observed == op.desired, "field does not round-trip");
    }
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(path: &[&str], old: Option<&Value>, desired: Option<Value>) -> Result<FieldEdit> {
        Ok(FieldEdit {
            path: path.iter().map(ToString::to_string).collect(),
            expected: blake3::Hash::from_hex(fingerprint(&old.cloned()))?,
            desired,
        })
    }

    #[test]
    fn renders_against_latest_unmanaged_content_and_binds_null_vs_absence() -> Result<()> {
        let original = "{\n// retain me\n\"a\":null,\"external\":77\n}";
        let mut edits = [
            field(&["a"], Some(&Value::Null), None)?,
            field(&["b"], None, Some(json!(true)))?,
        ];
        let output = render_fields(Format::Jsonc, original, &edits)?;
        assert!(output.contains("// retain me"));
        let value: Value =
            jsonc_parser::parse_to_serde_value(&output, &jsonc_parser::ParseOptions::default())?;
        assert_eq!(value, json!({"external":77,"b":true}));
        edits[1].expected = blake3::Hash::from_hex(fingerprint(&Some(Value::Null)))?;
        assert!(render_fields(Format::Jsonc, original, &edits).is_err());
        Ok(())
    }

    #[test]
    fn refuses_duplicate_or_nested_ownership_before_rendering() -> Result<()> {
        for other in [vec!["a"], vec!["a", "b"]] {
            assert!(
                render_fields(
                    Format::Toml,
                    "",
                    &[
                        field(&other, None, Some(json!(1)))?,
                        field(&["a"], None, Some(json!(2)))?,
                    ]
                )
                .is_err()
            );
        }
        Ok(())
    }
}
