//! Offline, deliberately bounded vocabulary for plugin parameter validation. Do not ignore
//! unknown assertion keywords: a plugin needing a richer schema cannot be approved by this host.
use super::{Path, R, Value, err};
fn accepts_type(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}
pub(super) fn validate(schema: &Value, value: &Value, p: &Path) -> R<()> {
    fn visit(s: &Value, v: &Value, p: &Path, depth: u8) -> R<()> {
        let invalid = || err("E_PLUGIN_PARAMS", p);
        let unsupported = || err("E_PLUGIN_SCHEMA", p);
        if depth > 32 {
            return Err(unsupported());
        }
        if let Some(b) = s.as_bool() {
            return if b { Ok(()) } else { Err(invalid()) };
        }
        let object = s.as_object().ok_or_else(unsupported)?;
        for (k, rule) in object {
            match k.as_str() {
                "type" => {
                    let accepts = |s: &str| accepts_type(v, s);
                    if !rule.as_str().is_some_and(accepts)
                        && !rule
                            .as_array()
                            .is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(accepts)))
                    {
                        return Err(invalid());
                    }
                }
                "const" if rule != v => return Err(invalid()),
                "$schema" | "title" | "description" | "default" | "examples" | "const" => {}
                "enum" => {
                    if !rule.as_array().ok_or_else(unsupported)?.contains(v) {
                        return Err(invalid());
                    }
                }
                "required" => {
                    if let Some(m) = v.as_object() {
                        for key in rule.as_array().ok_or_else(unsupported)? {
                            if !m.contains_key(key.as_str().ok_or_else(unsupported)?) {
                                return Err(invalid());
                            }
                        }
                    }
                }
                "properties" => {
                    let rules = rule.as_object().ok_or_else(unsupported)?;
                    if let Some(m) = v.as_object() {
                        for (k, val) in m {
                            if let Some(sub) = rules.get(k) {
                                visit(sub, val, p, depth + 1)?;
                            }
                        }
                    }
                }
                "additionalProperties" => {
                    if let Some(m) = v.as_object() {
                        for (k, val) in m {
                            if s["properties"].get(k).is_none() {
                                visit(rule, val, p, depth + 1)?;
                            }
                        }
                    }
                }
                "items" => {
                    if let Some(a) = v.as_array() {
                        for x in a {
                            visit(rule, x, p, depth + 1)?;
                        }
                    }
                }
                "minimum" | "maximum" => {
                    let n = rule.as_f64().ok_or_else(unsupported)?;
                    if v.as_f64()
                        .is_some_and(|x| if k == "minimum" { x < n } else { x > n })
                    {
                        return Err(invalid());
                    }
                }
                "minLength" | "maxLength" | "minItems" | "maxItems" => {
                    let n = rule.as_u64().ok_or_else(unsupported)?;
                    let len = if k.ends_with("Items") {
                        v.as_array().map(Vec::len)
                    } else {
                        v.as_str().map(|s| s.chars().count())
                    };
                    if len.is_some_and(|x| {
                        if k.starts_with("min") {
                            (x as u64) < n
                        } else {
                            (x as u64) > n
                        }
                    }) {
                        return Err(invalid());
                    }
                }
                _ => return Err(unsupported()),
            }
        }
        Ok(())
    }
    visit(schema, value, p, 0)
}
