//! Pure document projections and edits. This module performs no file or process I/O.
use serde::{Deserialize, Serialize};

/// Syntax used to read and edit a managed document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// Delimited text blocks.
    Text,
    /// JSON without comments.
    Json,
    /// JSON with comments.
    Jsonc,
    /// TOML tables and values.
    Toml,
    /// INI sections and keys.
    Ini,
}
/// Smallest unit of ownership within a shared document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selector {
    /// Delimited region in a text file.
    Block {
        /// Prefix introducing marker lines.
        prefix: String,
        /// Name distinguishing this block.
        marker: String,
    },
    /// Object or table path.
    Field(Vec<String>),
    /// One element of an unordered collection.
    Member {
        /// Path to the collection.
        path: Vec<String>,
        /// Fingerprint of the member.
        hash: String,
    },
    /// Field within a list entry selected by identity.
    Keyed {
        /// Path to the list.
        path: Vec<String>,
        /// Identity field name.
        key: String,
        /// Identity value.
        id: String,
        /// Relative path within the selected entry.
        field: Vec<String>,
    },
    /// Ordering of entries in a keyed list.
    KeyedOrder {
        /// Path to the list.
        path: Vec<String>,
        /// Field used to identify entries.
        key: String,
    },
}
fn paths_overlap(left: &[String], right: &[String]) -> bool {
    left.starts_with(right) || right.starts_with(left)
}
impl Selector {
    /// Return the structured path, if this is not a text block.
    #[must_use]
    pub fn path(&self) -> Option<&[String]> {
        match self {
            Self::Field(p)
            | Self::Member { path: p, .. }
            | Self::Keyed { path: p, .. }
            | Self::KeyedOrder { path: p, .. } => Some(p),
            Self::Block { .. } => None,
        }
    }
    /// Whether both selectors address the same keyed list entry.
    #[must_use]
    pub fn same_entry(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Keyed { path, key, id, .. }, Self::Keyed { path: rhs_path, key: rhs_key, id: rhs_id, .. })
                if (path, key, id) == (rhs_path, rhs_key, rhs_id)
        )
    }
    /// Whether ownership of one selection conflicts with the other.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Field(a), Self::Field(b)) => a.starts_with(b) || b.starts_with(a),
            (Self::Block { marker: a, .. }, Self::Block { marker: b, .. }) => a == b,
            (Self::Member { path: a, hash: x }, Self::Member { path: b, hash: y }) if a == b => {
                x == y
            }
            (
                Self::Keyed {
                    path: left_path,
                    key: left_key,
                    id: left_id,
                    field: left_field,
                },
                Self::Keyed {
                    path: right_path,
                    key: right_key,
                    id: right_id,
                    field: right_field,
                },
            ) if left_path == right_path => {
                left_key != right_key
                    || (left_id == right_id && paths_overlap(left_field, right_field))
            }
            (
                Self::KeyedOrder { path: a, key: k },
                Self::Keyed {
                    path: b, key: l, ..
                },
            )
            | (
                Self::Keyed {
                    path: a, key: k, ..
                },
                Self::KeyedOrder { path: b, key: l },
            ) if a == b => k != l,
            (Self::KeyedOrder { path: a, .. }, Self::KeyedOrder { path: b, .. }) if a == b => true,
            _ => match (self.path(), other.path()) {
                (Some(a), Some(b)) => a.starts_with(b) || b.starts_with(a),
                _ => true,
            },
        }
    }
}

/// Hash an atom, keeping absence distinct from explicit null.
#[must_use]
pub fn fingerprint(v: &Option<Value>) -> String {
    blake3::hash(serde_json::json!([v.is_some(), v]).to_string().as_bytes())
        .to_hex()
        .to_string()
}
use jsonc_parser::cst::CstObject;
mod adoption;
mod ini;
mod transaction;
pub use adoption::{Adoption, Legacy};
use anyhow::{Context, Result, bail, ensure};
use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstNode, CstRootNode},
};
use serde_json::Value;
use std::collections::BTreeSet;
pub use transaction::{FieldEdit, render_fields};

fn input(v: &Value) -> CstInputValue {
    match v {
        Value::Null => CstInputValue::Null,
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::Array(a) => CstInputValue::Array(a.iter().map(input).collect()),
        Value::Object(o) => {
            CstInputValue::Object(o.iter().map(|(k, v)| (k.clone(), input(v))).collect())
        }
    }
}
fn unique(n: &CstNode) -> Result<()> {
    if let Some(o) = n.as_object() {
        let mut keys = BTreeSet::new();
        for p in o.properties() {
            ensure!(
                keys.insert(
                    p.name()
                        .context("key")?
                        .decoded_value()
                        .map_err(|_| anyhow::anyhow!("key"))?
                ),
                "duplicate key"
            );
            unique(&p.value().context("value")?)?;
        }
    } else if let Some(a) = n.as_array() {
        for child in a.elements() {
            unique(&child)?;
        }
    }
    Ok(())
}
/// Returns true if any line in `text` starts with a block delimiter for `prefix`.
/// Shell here-strings (`cmd <<< "$var"`) and shift operators (`a >>> b`) are allowed.
#[must_use]
pub fn contains_block_marker(text: &str, prefix: &str) -> bool {
    let open = format!("{prefix} >>> ");
    let close = format!("{prefix} <<< ");
    text.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with(&open) || trimmed.starts_with(&close)
    })
}

fn block(doc: &str, prefix: &str, marker: &str) -> Result<Option<(usize, usize, usize, usize)>> {
    let begin = format!("{prefix} >>> {marker}");
    let end = format!("{prefix} <<< {marker}");
    delimited(doc, &begin, &end)
}
fn delimited(doc: &str, begin: &str, end: &str) -> Result<Option<(usize, usize, usize, usize)>> {
    let (mut opening, mut closing) = (None, None);
    let mut at = 0;
    for line in doc.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed == begin {
            ensure!(
                opening.is_none() && closing.is_none(),
                "duplicate or inverted marker"
            );
            opening = Some((at, at + line.len()));
        }
        if trimmed == end {
            ensure!(opening.is_some() && closing.is_none(), "invalid end marker");
            closing = Some((at, at + line.len()));
        }
        at += line.len();
    }
    match (opening, closing) {
        (Some((start, inner_start)), Some((inner_end, finish))) => {
            Ok(Some((start, inner_start, inner_end, finish)))
        }
        (None, None) => Ok(None),
        _ => bail!("unterminated block"),
    }
}
/// Edit returns the old managed value and new text. Omitted means inspect only;
/// Some(None) removes only the managed region. All offsets exclude the BOM.
///
/// # Errors
/// Fails on malformed input, ambiguous selectors or an unsupported edit.
pub fn edit(
    format: Format,
    source: &str,
    sel: &Selector,
    change: Option<&Option<Value>>,
    identity: Option<&Value>,
    created: bool,
) -> Result<(Option<Value>, String, bool)> {
    let (bom, src) = source
        .strip_prefix('\u{feff}')
        .map_or(("", source), |s| ("\u{feff}", s));
    ensure!(!src.contains('\0'), "binary text");
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    if let Selector::Block { prefix, marker } = sel {
        ensure!(format == Format::Text, "kind");
        return edit_block(bom, src, nl, prefix, marker, change);
    }
    if format == Format::Ini {
        let Selector::Field(path) = sel else {
            bail!("unsupported INI selector");
        };
        return ini::edit(bom, src, nl, path, change);
    }
    let path = sel.path().context("selector")?;
    let (key, parents) = path.split_last().context("empty path")?;
    let raw = if src.trim().is_empty() { "{}" } else { src };
    let options = ParseOptions {
        allow_comments: format == Format::Jsonc,
        allow_trailing_commas: format == Format::Jsonc,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        ..Default::default()
    };
    let (json, mut cst) = match format {
        Format::Text | Format::Ini => bail!("kind"),
        Format::Toml => (
            serde_json::to_value(toml::from_str::<toml::Table>(src)?)?,
            None,
        ),
        Format::Json | Format::Jsonc => {
            let cst = CstRootNode::parse(raw, &options)?;
            unique(&cst.value().context("document")?)?;
            let val = if format == Format::Json {
                serde_json::from_str(raw)?
            } else {
                jsonc_parser::parse_to_serde_value(raw, &options)?
            };
            (val, Some(cst))
        }
    };
    let mut parent = Some(&json);
    for k in parents {
        parent = match parent {
            None => None,
            Some(p) => p.as_object().context("scalar ancestor")?.get(k),
        }
    }
    let old = match parent {
        None => None,
        Some(p) => p.as_object().context("object parent")?.get(key).cloned(),
    };
    let (old, index, exists) = project(sel, old.as_ref(), identity)?;
    let Some(next) = change.filter(|v| *v != &old) else {
        return Ok((old, source.into(), exists));
    };
    let out = if let Some(cst) = cst.take() {
        let mut obj = cst.object_value().context("root")?;
        for k in parents {
            obj = obj.object_value_or_create(k).context("parent")?;
        }
        edit_json(&obj, key, sel, index, next.as_ref(), identity, created)?;

        cst.to_string()
    } else {
        let mut doc = src.parse::<toml_edit::DocumentMut>()?;
        let header = doc.as_table().is_empty() && !src.is_empty();
        if header {
            doc.set_trailing("");
        }
        let mut parent: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for p in parents {
            if !parent.contains_key(p) {
                parent.insert(p, toml_edit::Item::Table(toml_edit::Table::new()));
            }
            parent = parent
                .get_mut(p)
                .and_then(toml_edit::Item::as_table_like_mut)
                .context("parent")?;
        }
        toml_change(parent, key, sel, index, next.as_ref(), identity, created)?;
        let mut text = doc.to_string();
        if header {
            text = format!(
                "{}{}{}",
                src,
                if src.ends_with('\n') { "" } else { nl },
                text
            );
        }
        if nl == "\r\n" {
            text = text.replace("\r\n", "\n").replace('\n', nl);
        }
        text
    };
    Ok((old, format!("{bom}{out}"), exists))
}

fn project(
    sel: &Selector,
    value: Option<&Value>,
    identity: Option<&Value>,
) -> Result<(Option<Value>, Option<usize>, bool)> {
    let a = match sel {
        Selector::Field(_) => return Ok((value.cloned(), None, value.is_some())),
        Selector::Member { .. } | Selector::Keyed { .. } | Selector::KeyedOrder { .. } => value
            .map(|v| v.as_array().context("expected array"))
            .transpose()?
            .map_or_default(Vec::as_slice),
        Selector::Block { .. } => bail!("selector"),
    };
    if let Selector::KeyedOrder { key, .. } = sel {
        let declared = identity
            .and_then(Value::as_array)
            .context("declared order")?;
        let mut ids = BTreeSet::new();
        let mut present = Vec::new();
        let mut saw_undeclared = false;
        let mut prefix = true;
        for item in a {
            let k = item
                .get(key)
                .filter(|v| v.is_string() || v.is_boolean() || v.is_number())
                .context("missing match key")?;
            let h = fingerprint(&Some(k.clone()));
            ensure!(ids.insert(h), "duplicate match key");
            if declared.iter().any(|d| d == k) {
                if saw_undeclared {
                    prefix = false;
                }
                present.push(k.clone());
            } else {
                saw_undeclared = true;
            }
        }
        if present.is_empty() {
            return Ok((None, None, false));
        }
        return Ok((
            Some(serde_json::json!({"order": present, "prefix": prefix})),
            None,
            true,
        ));
    }
    let mut result = (None, None, false);
    let mut ids = BTreeSet::new();
    for (i, item) in a.iter().enumerate() {
        match sel {
            Selector::Member { hash, .. } if fingerprint(&Some(item.clone())) == *hash => {
                ensure!(!result.2, "ambiguous union member");
                result = (Some(item.clone()), Some(i), true);
            }
            Selector::Keyed { key, id, field, .. } => {
                let k = item
                    .get(key)
                    .filter(|v| v.is_string() || v.is_boolean() || v.is_number())
                    .context("missing match key")?;
                let h = fingerprint(&Some(k.clone()));
                ensure!(ids.insert(h.clone()), "duplicate match key");
                if &h == id {
                    let mut v = Some(item);
                    for k in field {
                        v = v
                            .map(|v| v.as_object().context("scalar ancestor"))
                            .transpose()?
                            .and_then(|o| o.get(k));
                    }
                    result = (v.cloned(), Some(i), true);
                }
            }
            _ => (),
        }
    }
    Ok(result)
}
fn json_field(obj: &CstObject, key: &str, next: Option<&Value>) {
    match (obj.get(key), next) {
        (Some(p), Some(v)) => p.set_value(input(v)),
        (None, Some(v)) => {
            obj.append(key, input(v));
        }
        (Some(p), None) => p.remove(),
        _ => (),
    }
}
fn toml_val(v: &Value) -> Result<toml_edit::Value> {
    Ok(Serialize::serialize(
        v,
        toml_edit::ser::ValueSerializer::new(),
    )?)
}
fn toml_field(t: &mut dyn toml_edit::TableLike, k: &str, v: Option<&Value>) -> Result<()> {
    if let Some(v) = v {
        let mut val = toml_val(v)?;
        if let Some(item) = t.get_mut(k) {
            if let Some(old) = item.as_value() {
                *val.decor_mut() = old.decor().clone();
            }
            // Replace only the value: reinserting the key discards its prefix comments.
            *item = val.into();
        } else {
            t.insert(k, val.into());
        }
    } else {
        t.remove(k);
    }
    Ok(())
}
fn edit_field(
    t: &mut dyn toml_edit::TableLike,
    path: &[String],
    v: Option<&Value>,
    created: bool,
) -> Result<()> {
    let (k, tail) = path.split_first().context("field")?;
    if tail.is_empty() {
        return toml_field(t, k, v);
    }
    if !t.contains_key(k) {
        t.insert(k, toml_edit::value(toml_edit::InlineTable::new()));
    }
    let child = t
        .get_mut(k)
        .and_then(toml_edit::Item::as_table_like_mut)
        .context("ancestor")?;
    edit_field(child, tail, v, created)?;
    if created && v.is_none() && child.is_empty() {
        t.remove(k);
    }
    Ok(())
}
fn toml_change(
    table: &mut dyn toml_edit::TableLike,
    name: &str,
    selector: &Selector,
    index: Option<usize>,
    replacement: Option<&Value>,
    identity: Option<&Value>,
    created: bool,
) -> Result<()> {
    if matches!(selector, Selector::Field(_)) {
        return toml_field(table, name, replacement);
    }
    if !table.contains_key(name) {
        table.insert(name, toml_edit::value(toml_edit::Array::new()));
    }
    let item = table.get_mut(name).context("array")?;
    if matches!(selector, Selector::Member { .. }) {
        if let Some(a) = item.as_array_mut() {
            if let Some(replacement) = replacement {
                a.push(toml_val(replacement)?);
            } else {
                a.remove(index.context("member")?);
            }
            return Ok(());
        }
        let a = item.as_array_of_tables_mut().context("array")?;
        if let Some(replacement) = replacement {
            a.push(
                toml_val(replacement)?
                    .as_inline_table()
                    .context("expected table")?
                    .clone()
                    .into_table(),
            );
        } else {
            a.remove(index.context("member")?);
        }
        return Ok(());
    }
    if let Selector::KeyedOrder { key, .. } = selector {
        return reorder_toml(item, key, identity);
    }
    let Selector::Keyed { key, field, .. } = selector else {
        bail!("selector")
    };

    let modify = |row: &mut dyn toml_edit::TableLike| -> Result<bool> {
        edit_field(row, field, replacement, created)?;
        Ok(created && replacement.is_none() && row.len() == 1)
    };
    if let Some(a) = item.as_array_mut() {
        let i = if let Some(i) = index {
            i
        } else {
            let mut row = toml_edit::InlineTable::new();
            row.insert(key, toml_val(identity.context("identity")?)?);
            a.push(row);
            a.len() - 1
        };
        if modify(
            a.get_mut(i)
                .and_then(toml_edit::Value::as_inline_table_mut)
                .context("row")?,
        )? {
            a.remove(i);
        }
    } else {
        let a = item.as_array_of_tables_mut().context("array of tables")?;
        let i = if let Some(i) = index {
            i
        } else {
            let mut table = toml_edit::Table::new();
            table.insert(
                key,
                toml_edit::value(toml_val(identity.context("identity")?)?),
            );
            a.push(table);
            a.len() - 1
        };
        if modify(a.get_mut(i).context("row")?)? {
            a.remove(i);
        }
    }
    Ok(())
}
/// Check that managed and adoptable spans are disjoint.
/// # Errors
/// Fails on malformed delimiters or overlapping spans.
pub fn disjoint<'a>(
    src: &str,
    selectors: impl Iterator<Item = (&'a Selector, Option<&'a Adoption>)>,
) -> Result<()> {
    let mut spans = vec![];
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    for (sel, adoption) in selectors {
        if let Some(adoption) = adoption
            && let Some(span) = adoption.span(src, sel)?
        {
            spans.push(span);
        }
        if let Selector::Block { prefix, marker } = sel
            && let Some((a, _, _, b)) = block(src, prefix, marker)?
        {
            spans.push((a, b));
        }
    }
    spans.sort_unstable();
    ensure!(
        spans.windows(2).all(|w| w[0].1 <= w[1].0),
        "overlapping blocks"
    );
    Ok(())
}

fn reorder_toml(item: &mut toml_edit::Item, key: &str, identity: Option<&Value>) -> Result<()> {
    let declared = identity
        .and_then(Value::as_array)
        .context("declared order")?;
    let rank_of = |val: Option<Value>| -> usize {
        val.and_then(|replacement| declared.iter().position(|d| d == &replacement))
            .unwrap_or(usize::MAX)
    };
    if let Some(a) = item.as_array_mut() {
        let mut entries: Vec<(usize, usize, toml_edit::Value)> = a
            .iter()
            .cloned()
            .enumerate()
            .map(|(idx, val)| {
                let key_val = val
                    .as_inline_table()
                    .and_then(|tbl| tbl.get(key))
                    .and_then(|kv| toml::from_str::<toml::Table>(&format!("k = {kv}")).ok())
                    .and_then(|tbl| serde_json::to_value(&tbl["k"]).ok());
                (rank_of(key_val), idx, val)
            })
            .collect();
        entries.sort_by_key(|(rank, idx, _)| (*rank, *idx));
        let trailing = a.trailing().clone();
        let trailing_comma = a.trailing_comma();
        let decor = a.decor().clone();
        let mut next = toml_edit::Array::new();
        for (_, _, val) in entries {
            next.push_formatted(val);
        }
        next.set_trailing(trailing);
        next.set_trailing_comma(trailing_comma);
        *next.decor_mut() = decor;
        *a = next;
        return Ok(());
    }
    let a = item.as_array_of_tables_mut().context("array of tables")?;
    let mut positions: Vec<Option<isize>> = a.iter().map(toml_edit::Table::position).collect();
    positions.sort_by_key(|p| p.unwrap_or(isize::MAX));
    let mut entries: Vec<(usize, usize, toml_edit::Table)> = a
        .iter()
        .cloned()
        .enumerate()
        .map(|(idx, tbl)| {
            let key_val = tbl
                .get(key)
                .and_then(toml_edit::Item::as_value)
                .and_then(|kv| toml::from_str::<toml::Table>(&format!("k = {kv}")).ok())
                .and_then(|tbl| serde_json::to_value(&tbl["k"]).ok());
            (rank_of(key_val), idx, tbl)
        })
        .collect();
    entries.sort_by_key(|(rank, idx, _)| (*rank, *idx));
    let mut next = toml_edit::ArrayOfTables::new();
    for (slot, ((_, _, mut tbl), pos)) in entries.into_iter().zip(positions).enumerate() {
        tbl.set_position(pos);
        if slot > 0 && tbl.decor().prefix().and_then(|selector| selector.as_str()) == Some("") {
            tbl.decor_mut().set_prefix("\n");
        }
        next.push(tbl);
    }
    *a = next;
    Ok(())
}

fn edit_block(
    bom: &str,
    src: &str,
    nl: &str,
    prefix: &str,
    marker: &str,
    change: Option<&Option<Value>>,
) -> Result<(Option<Value>, String, bool)> {
    let range = block(src, prefix, marker)?;
    let old = range.map(|(_, l, r, _)| {
        let region = &src[l..r];
        Value::String(
            region
                .strip_suffix("\r\n")
                .or_else(|| region.strip_suffix('\n'))
                .unwrap_or(region)
                .replace("\r\n", "\n"),
        )
    });
    let Some(next) = change else {
        return Ok((old, format!("{bom}{src}"), range.is_some()));
    };
    let replacement = match next {
        Some(value) => {
            let text = value.as_str().context("block body")?;
            ensure!(!contains_block_marker(text, prefix), "embedded marker");
            let body = text.replace('\n', nl);
            let sep = if body.is_empty() { "" } else { nl };
            format!("{prefix} >>> {marker}{nl}{body}{sep}{prefix} <<< {marker}{nl}")
        }
        None => String::new(),
    };
    let out = if let Some((a, _, _, b)) = range {
        format!("{bom}{}{replacement}{}", &src[..a], &src[b..])
    } else {
        let sep = if !replacement.is_empty() && !src.is_empty() && !src.ends_with('\n') {
            nl
        } else {
            ""
        };
        format!("{bom}{src}{sep}{replacement}")
    };
    Ok((old, out, range.is_some()))
}

fn edit_json(
    obj: &CstObject,
    key: &str,
    sel: &Selector,
    index: Option<usize>,
    next: Option<&Value>,
    identity: Option<&Value>,
    created: bool,
) -> Result<()> {
    match sel {
        Selector::Field(_) => json_field(obj, key, next),
        Selector::Member { .. } => {
            let a = obj.array_value_or_create(key).context("array")?;
            if let Some(v) = next {
                a.append(input(v));
            } else {
                index
                    .and_then(|i| a.elements().try_remove(i))
                    .context("member")?
                    .remove();
            }
        }
        Selector::Keyed { key: id, field, .. } => {
            let a = obj.array_value_or_create(key).context("array")?;
            let row = if let Some(i) = index {
                a.elements().try_remove(i).context("row index")?
            } else {
                a.append(CstInputValue::Object(vec![(
                    id.clone(),
                    input(identity.context("identity")?),
                )]))
            };
            let row = row.as_object().context("row")?;
            let mut obj = row.clone();
            let (last, parents) = field.split_last().context("field")?;
            let mut ancestors = Vec::new();
            for p in parents {
                let child = obj.object_value_or_create(p).context("field")?;
                if created && next.is_none() {
                    ancestors.push((obj, p, child.clone()));
                }
                obj = child;
            }
            json_field(&obj, last, next);
            for (parent, p, child) in ancestors.into_iter().rev() {
                if !child.properties().is_empty() {
                    break;
                }
                parent.get(p).context("parent")?.remove();
            }
            if created && next.is_none() && row.properties().len() == 1 {
                row.remove();
            }
        }
        Selector::KeyedOrder { key: id, .. } => {
            let a = obj.array_value_or_create(key).context("array")?;
            let declared = identity
                .and_then(Value::as_array)
                .context("declared order")?;
            a.sort_elements().by_key(|el| {
                el.as_object()
                    .and_then(|o| o.get(id))
                    .and_then(|p| p.value())
                    .and_then(|v| serde_json::from_str::<Value>(&v.to_string()).ok())
                    .and_then(|v| declared.iter().position(|d| d == &v))
                    .unwrap_or(usize::MAX)
            });
        }
        Selector::Block { .. } => bail!("selector"),
    }
    Ok(())
}
