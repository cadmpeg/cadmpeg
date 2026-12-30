// SPDX-License-Identifier: Apache-2.0
//! Parsers for `Global/History`, `Global/ElemTable`, and
//! `Global/DocumentIncrementTable`, plus current-copy partition routing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::reader::{decode_object_at, GraphLimits};
use crate::schema::{Schema, FIRST_CLASS_TAG};
use crate::value::{format_guid, FieldValue};

// resource-cap: MAX_HISTORY_EPISODES = 2
const MAX_HISTORY_EPISODES: usize = 1_000_000;
// resource-cap: MAX_GRAVEYARD_ROWS = 2
const MAX_GRAVEYARD_ROWS: usize = 1_000_000;
// resource-cap: MAX_ELEM_TABLE_ROWS = 2
const MAX_ELEM_TABLE_ROWS: usize = 2_000_000;
// resource-cap: MAX_SCHEMA_LAYOUT_STEPS = 2
const MAX_SCHEMA_LAYOUT_STEPS: usize = 10_000;

/// One element entry from `Global/ElemTable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ElemIdentity {
    pub(crate) element_id: u64,
    pub(crate) original_id_suffix: u64,
    pub(crate) creation_episode: u32,
    pub(crate) stored_revision: u32,
    pub(crate) user_revision: u32,
    pub(crate) owning_element_id: Option<u64>,
    pub(crate) partition_id: i64,
    pub(crate) unique_id: String,
}

/// Decoded `Global/ElemTable` index.
#[derive(Debug, Clone, Default)]
pub(crate) struct ElemTable {
    pub(crate) stride: usize,
    pub(crate) id_leaf_offset: usize,
    pub(crate) id_leaf_size: usize,
    pub(crate) entries: BTreeMap<u64, ElemIdentity>,
    pub(crate) graveyard_count: usize,
}

/// One row of `Global/DocumentIncrementTable`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IncrementRow {
    pub(crate) greatest_episode: i64,
    pub(crate) total_episodes: u64,
    pub(crate) stored_elements: u64,
    pub(crate) redirects: Vec<(i64, u64)>,
}

/// Decodes episode GUIDs from an inflated `Global/History` stream.
pub(crate) fn parse_history(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    schema: &Schema,
    allow_deferred: bool,
) -> Result<Result<Vec<String>, String>, CodecError> {
    let Some(tag) = u16_at(bytes, 0) else {
        return Ok(Err("truncated `Global/History` tag".into()));
    };
    if schema
        .class(tag)
        .is_none_or(|c| c.name.as_ref() != "DocumentHistory")
    {
        return Ok(Err(
            "`Global/History` root class is not DocumentHistory".into()
        ));
    }
    let limits = GraphLimits::for_body_len(bytes.len());
    let (root, mut pos) = match decode_object_at(ctx, bytes, schema, 2, tag, &limits)? {
        Ok(pair) => pair,
        Err(e) => return Ok(Err(e.to_string())),
    };
    let Some(inline) = root
        .get("m_episodeList")
        .and_then(|v| v.get("m_oEpisodes"))
        .and_then(FieldValue::as_array)
    else {
        return Ok(Err(
            "`Global/History` missing m_episodeList.m_oEpisodes".into()
        ));
    };
    if !allow_deferred && !inline.is_empty() {
        return Ok(Err(
            "`Global/History` contains deferred inline episodes".into()
        ));
    }
    let Some(rem_inline) = bytes.len().checked_sub(pos) else {
        return Ok(Err("`Global/History` offset past end of stream".into()));
    };
    if inline.len() > MAX_HISTORY_EPISODES || inline.len() > rem_inline {
        return Ok(Err(
            "`Global/History` inline episode count exceeds limit".into()
        ));
    }
    let Some(episode_tag) = schema.named("Episode").map(|c| c.tag) else {
        return Ok(Err("Episode class absent from schema".into()));
    };
    if let Some(ctx) = ctx {
        if !inline.is_empty() {
            let est = inline
                .len()
                .checked_mul(std::mem::size_of::<String>())
                .ok_or_else(|| CodecError::Malformed("history episode size overflow".into()))?;
            ctx.admit_optional(
                u64_from_index(est),
                u64_from_index(inline.len()),
                "parse Revit History deferred episodes",
            )?;
        }
    }
    let mut deferred = Vec::with_capacity(inline.len().min(4096));
    for _ in inline {
        let (ep, next) = match decode_object_at(ctx, bytes, schema, pos, episode_tag, &limits)? {
            Ok(pair) => pair,
            Err(e) => return Ok(Err(e.to_string())),
        };
        if next <= pos {
            return Ok(Err(
                "`Global/History` inline episode made zero byte progress".into(),
            ));
        }
        match extract_episode_guid(&ep) {
            Ok(g) => deferred.push(g),
            Err(e) => return Ok(Err(e)),
        }
        pos = next;
    }

    let Some(count_u32) = u32_at(bytes, pos) else {
        return Ok(Err("truncated episode count".into()));
    };
    let Ok(count) = usize::try_from(count_u32) else {
        return Ok(Err("episode count overflow".into()));
    };
    let Some(after_cnt) = pos.checked_add(4) else {
        return Ok(Err("episode offset overflow".into()));
    };
    pos = after_cnt;
    let Some(rem_eps) = bytes.len().checked_sub(pos) else {
        return Ok(Err(
            "`Global/History` episode offset past end of stream".into()
        ));
    };
    if count > MAX_HISTORY_EPISODES || count > rem_eps {
        return Ok(Err("`Global/History` episode count exceeds limit".into()));
    }
    if let Some(ctx) = ctx {
        if count > 0 {
            let est = count
                .checked_mul(std::mem::size_of::<String>())
                .ok_or_else(|| CodecError::Malformed("history episode size overflow".into()))?;
            ctx.admit_optional(
                u64_from_index(est),
                u64_from_index(count),
                "parse Revit History episodes",
            )?;
        }
    }
    let mut guids = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let (ep, next) = match decode_object_at(ctx, bytes, schema, pos, episode_tag, &limits)? {
            Ok(pair) => pair,
            Err(e) => return Ok(Err(e.to_string())),
        };
        if next <= pos {
            return Ok(Err(
                "`Global/History` episode made zero byte progress".into()
            ));
        }
        match extract_episode_guid(&ep) {
            Ok(g) => guids.push(g),
            Err(e) => return Ok(Err(e)),
        }
        pos = next;
    }
    if bytes.get(pos..) != Some(&[0_u8; 4][..]) {
        return Ok(Err(format!(
            "`Global/History` unexpected trailer at {pos} (len {})",
            bytes.len()
        )));
    }
    if !deferred.is_empty() && deferred != guids {
        return Ok(Err(
            "`Global/History` deferred and counted episodes disagree".into(),
        ));
    }
    Ok(Ok(guids))
}

fn extract_episode_guid(obj: &crate::value::ObjData) -> Result<String, String> {
    let raw = obj
        .get("m_eGUID")
        .and_then(FieldValue::as_guid_deep)
        .ok_or("Episode missing GUID bytes")?;
    Ok(format_guid(raw))
}

/// Decodes `Global/DocumentIncrementTable` into routing rows.
pub(crate) fn parse_increment_table(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    schema: &Schema,
) -> Result<Result<Vec<IncrementRow>, String>, CodecError> {
    let Some(tag) = u16_at(bytes, 0) else {
        return Ok(Err("truncated `DocumentIncrementTable` tag".into()));
    };
    if schema
        .class(tag)
        .is_none_or(|c| c.name.as_ref() != "DocumentIncrementTable")
    {
        return Ok(Err(
            "`Global/DocumentIncrementTable` root class mismatch".into()
        ));
    }
    let limits = GraphLimits::for_body_len(bytes.len());
    let (root, end) = match decode_object_at(ctx, bytes, schema, 2, tag, &limits)? {
        Ok(pair) => pair,
        Err(e) => return Ok(Err(e.to_string())),
    };
    if bytes.get(end..) != Some(&[0_u8; 4][..]) {
        return Ok(Err(format!(
            "`Global/DocumentIncrementTable` unexpected trailer at {end} (len {})",
            bytes.len()
        )));
    }
    let Some(gval) = root.get("m_increments") else {
        return Ok(Err("missing m_increments".into()));
    };
    let global_rows = match decode_increment_rows(gval) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let Some(lval) = root.get("m_localIncrements") else {
        return Ok(Err("missing m_localIncrements".into()));
    };
    let local_rows = match decode_increment_rows(lval) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    if global_rows == local_rows {
        return Ok(Ok(global_rows));
    }
    if is_compacted_local(&global_rows, &local_rows) {
        return Ok(Ok(local_rows));
    }
    Ok(Err(
        "global and local increment routing tables disagree".into()
    ))
}

fn is_compacted_local(global: &[IncrementRow], local: &[IncrementRow]) -> bool {
    let ([local_row], Some(last_global)) = (local, global.last()) else {
        return false;
    };
    local_row.stored_elements > 0
        && local_row.greatest_episode == last_global.greatest_episode
        && local_row.total_episodes == last_global.total_episodes
        && local_row.redirects.iter().all(|(target, _)| *target == -1)
        && local_row
            .redirects
            .last()
            .is_none_or(|&(_, count)| count == local_row.stored_elements)
}

fn decode_increment_rows(val: &FieldValue) -> Result<Vec<IncrementRow>, String> {
    let items = val.as_array().ok_or("increment rows not an array")?;
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_obj().ok_or("increment row not an object")?;
        let greatest_episode = obj
            .get("m_greatest")
            .and_then(|v| v.get("m_id"))
            .and_then(FieldValue::as_i64)
            .ok_or("increment m_greatest missing")?;
        let total_episodes = obj
            .get("m_totalEpisodes")
            .and_then(FieldValue::as_u64)
            .ok_or("increment m_totalEpisodes missing")?;
        let stored_elements = obj
            .get("m_totalElements")
            .and_then(FieldValue::as_u64)
            .ok_or("increment m_totalElements missing")?;
        let vers = obj
            .array_field("m_incrementVersions")
            .ok_or("increment m_incrementVersions missing")?;
        let mut redirects = Vec::with_capacity(vers.len());
        for v in vers {
            let vobj = v.as_obj().ok_or("increment version not an object")?;
            let cause = vobj
                .i64_field("m_causedByIncrementNumber")
                .ok_or("missing m_causedByIncrementNumber")?;
            let count = vobj
                .get("m_totalElements")
                .and_then(FieldValue::as_u64)
                .ok_or("missing version m_totalElements")?;
            redirects.push((cause, count));
        }
        rows.push(IncrementRow {
            greatest_episode,
            total_episodes,
            stored_elements,
            redirects,
        });
    }
    Ok(rows)
}

/// Routes a modification `episode` to its current partition index.
pub(crate) fn route_episode(
    episode: u32,
    increments: &[IncrementRow],
    present: &BTreeSet<u32>,
) -> Option<u32> {
    let mut idx = increments
        .iter()
        .position(|r| r.greatest_episode >= i64::from(episode))?;
    for _ in 0..=increments.len() {
        let row = increments.get(idx)?;
        if row.stored_elements > 0 {
            let part = u32::try_from(idx).ok()?;
            return present.contains(&part).then_some(part);
        }
        let &(target, count) = row.redirects.last()?;
        if count != 0 || target < 0 {
            return None;
        }
        let next = usize::try_from(target).ok()?;
        if next <= idx || next >= increments.len() {
            return None;
        }
        idx = next;
    }
    None
}

#[derive(Clone)]
struct FixedLeaf {
    path: String,
    offset: usize,
    size: usize,
}

fn fixed_layout(schema: &Schema, tag: u16) -> Result<(usize, Vec<FixedLeaf>), String> {
    fn visit(
        schema: &Schema,
        tag: u16,
        prefix: &str,
        pos: &mut usize,
        leaves: &mut Vec<FixedLeaf>,
        depth: usize,
        steps: &mut usize,
    ) -> Result<(), String> {
        if depth >= 128 {
            return Err("ElemRec layout recursion limit".into());
        }
        let cls = schema.class(tag).ok_or("ElemRec class absent")?;
        *steps = cls
            .fields
            .len()
            .checked_add(1)
            .and_then(|n| steps.checked_add(n))
            .ok_or("ElemRec step overflow")?;
        if *steps > MAX_SCHEMA_LAYOUT_STEPS {
            return Err("ElemRec layout step limit exceeded".into());
        }
        if cls.parent_tag >= FIRST_CLASS_TAG {
            let next_depth = depth.checked_add(1).ok_or("ElemRec depth overflow")?;
            visit(
                schema,
                cls.parent_tag,
                prefix,
                pos,
                leaves,
                next_depth,
                steps,
            )?;
        }
        for f in &cls.fields {
            if f.flags & 2 != 0 {
                continue;
            }
            if f.flags != 0 || f.modifier != 0 {
                return Err(format!("non-fixed ElemRec field {}.{}", cls.name, f.name));
            }
            let path = if prefix.is_empty() {
                f.name.to_string()
            } else {
                format!("{prefix}.{}", f.name)
            };
            if f.base == 14 {
                if f.references.len() != 1 {
                    return Err("ElemRec inline reference count mismatch".into());
                }
                let next_depth = depth.checked_add(1).ok_or("ElemRec depth overflow")?;
                visit(
                    schema,
                    f.references[0].tag,
                    &path,
                    pos,
                    leaves,
                    next_depth,
                    steps,
                )?;
            } else {
                let size = match f.base {
                    1 | 2 => 1,
                    3 => 2,
                    4..=6 => 4,
                    7 | 11 => 8,
                    9 => 16,
                    other => return Err(format!("unsupported ElemRec primitive {other}")),
                };
                leaves.push(FixedLeaf {
                    path,
                    offset: *pos,
                    size,
                });
                *pos = pos.checked_add(size).ok_or("ElemRec size overflow")?;
            }
        }
        Ok(())
    }
    let mut size = 0;
    let mut leaves = Vec::new();
    visit(schema, tag, "", &mut size, &mut leaves, 0, &mut 0)?;
    Ok((size, leaves))
}

fn find_leaf(leaves: &[FixedLeaf], prefix: &str) -> Result<usize, String> {
    let mut hits = leaves
        .iter()
        .enumerate()
        .filter(|(_, l)| l.path.starts_with(prefix));
    match (hits.next(), hits.next()) {
        (Some((idx, _)), None) => Ok(idx),
        _ => Err(format!("missing or ambiguous ElemRec leaf `{prefix}`")),
    }
}

fn read_leaf_u64(row: &[u8], leaf: &FixedLeaf) -> Result<u64, String> {
    let end = leaf
        .offset
        .checked_add(leaf.size)
        .ok_or("ElemRec leaf overflow")?;
    let bytes = row.get(leaf.offset..end).ok_or("truncated ElemRec leaf")?;
    match leaf.size {
        4 => View::u32_le_at(bytes, 0)
            .map(u64::from)
            .ok_or_else(|| "truncated 32-bit ElemRec leaf".to_owned()),
        8 => View::u64_le_at(bytes, 0).ok_or_else(|| "truncated 64-bit ElemRec leaf".to_owned()),
        _ => Err("unsupported ElemRec id width".into()),
    }
}

/// Decodes `Global/ElemTable` using the file's own `ElemTable` schema.
pub(crate) fn parse_elem_table(
    ctx: Option<&DecodeContext<'_>>,
    bytes: &[u8],
    schema: &Schema,
    episodes: &[String],
) -> Result<Result<ElemTable, String>, CodecError> {
    if bytes.len() < 6 {
        return Ok(Err("`Global/ElemTable` shorter than header".into()));
    }
    let Some(tag) = u16_at(bytes, 0) else {
        return Ok(Err("truncated `Global/ElemTable` tag".into()));
    };
    let Some(table_cls) = schema.class(tag) else {
        return Ok(Err("`ElemTable` class absent".into()));
    };
    if table_cls.name.as_ref() != "ElemTable" {
        return Ok(Err(format!(
            "`Global/ElemTable` root is `{}` instead of `ElemTable`",
            table_cls.name
        )));
    }
    let Some(elem_arr) = table_cls.fields.first() else {
        return Ok(Err("ElemTable missing m_elemArr".into()));
    };
    if elem_arr.name.as_ref() != "m_elemArr" || elem_arr.references.len() != 1 {
        return Ok(Err("ElemTable m_elemArr descriptor unexpected".into()));
    }
    let (stride, leaves) = match fixed_layout(schema, elem_arr.references[0].tag) {
        Ok(l) => l,
        Err(e) => return Ok(Err(e)),
    };
    if stride == 0 {
        return Ok(Err("ElemRec stride is zero".into()));
    }
    let Some(count_u32) = u32_at(bytes, 2) else {
        return Ok(Err("truncated ElemTable count".into()));
    };
    let Ok(count) = usize::try_from(count_u32) else {
        return Ok(Err("ElemTable count overflow".into()));
    };
    if count > MAX_ELEM_TABLE_ROWS {
        return Ok(Err(format!("ElemTable row count {count} exceeds limit")));
    }
    let Some(rows_end) = count.checked_mul(stride).and_then(|n| n.checked_add(6)) else {
        return Ok(Err("ElemTable array byte length overflow".into()));
    };
    let Some(rows) = bytes.get(6..rows_end) else {
        return Ok(Err("truncated ElemTable records array".into()));
    };
    if let Some(ctx) = ctx {
        if count > 0 {
            let est = count
                .checked_mul(std::mem::size_of::<ElemIdentity>())
                .ok_or_else(|| CodecError::Malformed("elem table size overflow".into()))?;
            ctx.admit_optional(
                u64_from_index(est),
                u64_from_index(count),
                "parse Revit ElemTable",
            )?;
        }
    }

    let id_leaf = match find_leaf(&leaves, "m_id.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let orig_leaf = match find_leaf(&leaves, "m_history.m_originalElementId.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let create_leaf = match find_leaf(&leaves, "m_history.m_creationDate.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let mod_leaf = match find_leaf(&leaves, "m_history.m_lastModificationDate.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let user_mod_leaf = match find_leaf(&leaves, "m_history.m_lastUserModificationDate.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let owner_leaf = match find_leaf(&leaves, "m_OwningElementId.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };
    let part_leaf = match find_leaf(&leaves, "m_partitionId.") {
        Ok(i) => &leaves[i],
        Err(e) => return Ok(Err(e)),
    };

    let mut entries = BTreeMap::new();
    for row in rows.chunks_exact(stride) {
        let element_id = match read_leaf_u64(row, id_leaf) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let original_id_suffix = match read_leaf_u64(row, orig_leaf) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let creation_episode = match read_leaf_u64(row, create_leaf)
            .and_then(|v| u32::try_from(v).map_err(|_| "creation episode overflow".to_owned()))
        {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let stored_revision = match read_leaf_u64(row, mod_leaf)
            .and_then(|v| u32::try_from(v).map_err(|_| "stored revision overflow".to_owned()))
        {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let user_revision = match read_leaf_u64(row, user_mod_leaf)
            .and_then(|v| u32::try_from(v).map_err(|_| "user revision overflow".to_owned()))
        {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let raw_owner = match read_leaf_u64(row, owner_leaf) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let is_unset_owner = if owner_leaf.size == 4 {
            raw_owner == 0 || raw_owner == u64::from(u32::MAX)
        } else {
            raw_owner == 0 || raw_owner == u64::MAX
        };
        let owning_element_id = (!is_unset_owner).then_some(raw_owner);
        let raw_part = match read_leaf_u64(row, part_leaf) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let Ok(raw_part_u32) = u32::try_from(raw_part) else {
            return Ok(Err("partition id overflow".into()));
        };
        let partition_id = i64::from(i32::from_ne_bytes(raw_part_u32.to_ne_bytes()));
        let unique_id = usize::try_from(creation_episode)
            .ok()
            .and_then(|ce| episodes.len().checked_sub(ce))
            .and_then(|after| after.checked_sub(1))
            .and_then(|idx| episodes.get(idx))
            .map(|ep| format!("{ep}-{original_id_suffix:08x}"))
            .unwrap_or_default();

        entries.insert(
            element_id,
            ElemIdentity {
                element_id,
                original_id_suffix,
                creation_episode,
                stored_revision,
                user_revision,
                owning_element_id,
                partition_id,
                unique_id,
            },
        );
    }

    let mut pos = rows_end;
    let grave_count = if let Some(raw_gc) = u32_at(bytes, pos) {
        let Ok(gc) = usize::try_from(raw_gc) else {
            return Ok(Err("graveyard count overflow".into()));
        };
        let Some(after_gc) = pos.checked_add(4) else {
            return Ok(Err("graveyard offset overflow".into()));
        };
        let Some(max_by_len) = bytes.len().checked_sub(after_gc) else {
            return Ok(Err("ElemTable graveyard offset past end of stream".into()));
        };
        if gc > MAX_GRAVEYARD_ROWS || gc > max_by_len {
            return Ok(Err(format!(
                "ElemTable graveyard count {gc} exceeds bounds ({max_by_len})"
            )));
        }
        pos = after_gc;
        if let Some(gf) = table_cls.fields.get(1) {
            if gf.references.len() == 1 {
                let limits = GraphLimits::for_body_len(bytes.len());
                for _ in 0..gc {
                    match decode_object_at(ctx, bytes, schema, pos, gf.references[0].tag, &limits)?
                    {
                        Ok((_, next)) => {
                            if next <= pos {
                                return Ok(Err(
                                    "`Global/ElemTable` graveyard row made zero byte progress"
                                        .into(),
                                ));
                            }
                            pos = next;
                        }
                        Err(e) => {
                            return Ok(Err(format!(
                                "`Global/ElemTable` graveyard row decode failed: {e}"
                            )));
                        }
                    }
                }
            }
        }
        gc
    } else {
        0
    };
    // discarded-value: trailing bytes after graveyard rows are not validated by this reader
    let _ = pos;

    Ok(Ok(ElemTable {
        stride,
        id_leaf_offset: id_leaf.offset,
        id_leaf_size: id_leaf.size,
        entries,
        graveyard_count: grave_count,
    }))
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    View::u16_le_at(bytes, offset)
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(bytes, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    fn build_elem_table_schema(id_base: u32) -> (Schema, u16, u16) {
        let mut sb = SchemaBuilder::new(true);
        let empty = sb.add_class("Empty", 0, &[]);
        let id_cls = sb.add_class("ElementId", 0, &[("m_value", id_base, None)]);
        let hist_cls = sb.add_class(
            "ElemHistory",
            0,
            &[
                ("m_originalElementId", 14, Some(id_cls)),
                ("m_creationDate", 14, Some(id_cls)),
                ("m_lastModificationDate", 14, Some(id_cls)),
                ("m_lastUserModificationDate", 14, Some(id_cls)),
            ],
        );
        let part_cls = sb.add_class("PartitionId", 0, &[("m_id", 4, None)]);
        let rec_cls = sb.add_class(
            "ElemRec",
            0,
            &[
                ("m_id", 14, Some(id_cls)),
                ("m_history", 14, Some(hist_cls)),
                ("m_OwningElementId", 14, Some(id_cls)),
                ("m_partitionId", 14, Some(part_cls)),
            ],
        );
        let et_cls = sb.add_class(
            "ElemTable",
            0,
            &[
                ("m_elemArr", 0x500e, Some(rec_cls)),
                ("m_grave", 0x500e, Some(empty)),
            ],
        );
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();
        (sch, et_cls, empty)
    }

    #[test]
    fn rejects_zero_byte_progress_in_graveyard_and_huge_graveyard_count() {
        let (sch, et_cls, _) = build_elem_table_schema(11);
        let mut bogus = Vec::new();
        bogus.extend_from_slice(&et_cls.to_le_bytes());
        bogus.extend_from_slice(&0_u32.to_le_bytes());
        bogus.extend_from_slice(&1_000_000_u32.to_le_bytes());
        bogus.extend_from_slice(&0_u32.to_le_bytes());
        assert!(parse_elem_table(None, &bogus, &sch, &[]).unwrap().is_err());

        // Count fits within remaining bytes, but Empty graveyard row consumes 0 bytes.
        let mut zero_prog = Vec::new();
        zero_prog.extend_from_slice(&et_cls.to_le_bytes());
        zero_prog.extend_from_slice(&0_u32.to_le_bytes());
        zero_prog.extend_from_slice(&2_u32.to_le_bytes());
        zero_prog.extend_from_slice(&[0_u8; 8]);
        let err = parse_elem_table(None, &zero_prog, &sch, &[])
            .unwrap()
            .unwrap_err();
        assert!(err.contains("zero byte progress"), "got {err}");
    }

    #[test]
    fn rejects_zero_byte_progress_in_history_episodes() {
        let mut sb = SchemaBuilder::new(true);
        let ep_list = sb.add_class("EpisodeList", 0, &[("m_oEpisodes", 0x5004, None)]);
        let doc_hist = sb.add_class(
            "DocumentHistory",
            0,
            &[("m_episodeList", 14, Some(ep_list))],
        );
        sb.add_class("Episode", 0, &[]);
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();

        let mut raw = Vec::new();
        raw.extend_from_slice(&doc_hist.to_le_bytes());
        raw.extend_from_slice(&0_u32.to_le_bytes()); // inline episodes = 0
        raw.extend_from_slice(&1_u32.to_le_bytes()); // counted episodes = 1
        raw.extend_from_slice(&[0_u8; 4]);
        let err = parse_history(None, &raw, &sch, false).unwrap().unwrap_err();
        assert!(err.contains("zero byte progress"), "got {err}");
    }

    #[test]
    fn parses_32bit_and_64bit_elem_tables_and_charges_budget() {
        for (id_base, expected_stride, expected_id_size) in
            [(4_u32, 28_usize, 4_usize), (11, 52, 8)]
        {
            let (sch, et_cls, _) = build_elem_table_schema(id_base);
            let mut raw = Vec::new();
            raw.extend_from_slice(&et_cls.to_le_bytes());
            raw.extend_from_slice(&1_u32.to_le_bytes());
            let mut row = vec![0_u8; expected_stride];
            if expected_id_size == 4 {
                row[0..4].copy_from_slice(&42_u32.to_le_bytes());
            } else {
                row[0..8].copy_from_slice(&42_u64.to_le_bytes());
            }
            raw.extend_from_slice(&row);
            raw.extend_from_slice(&0_u32.to_le_bytes());
            raw.extend_from_slice(&0_u32.to_le_bytes());
            let tbl = parse_elem_table(None, &raw, &sch, &[]).unwrap().unwrap();
            assert_eq!(tbl.stride, expected_stride);
            assert_eq!(tbl.id_leaf_offset, 0);
            assert_eq!(tbl.id_leaf_size, expected_id_size);
            assert!(tbl.entries.contains_key(&42));

            let arena = cadmpeg_core::decode::DecodeArena::new();
            let mut policy = cadmpeg_core::decode::DecodePolicy::default();
            policy.limits.max_retained_bytes = 8;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let err = parse_elem_table(Some(&ctx), &raw, &sch, &[]).expect_err("budget refusal");
            assert!(matches!(err, CodecError::ResourceLimit(_)), "got {err:?}");
        }
    }
}
