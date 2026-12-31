// SPDX-License-Identifier: Apache-2.0
//! Complete surface allocations and their distinct source record ownership.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::payload_content::{FeaturePayloadBlock, FeaturePayloadContent};
use super::surface_branches::FeatureSurfaceConstructionBranch;
use super::{offset_data_block_bytes, FeatureOperationLabel, FeatureSurfaceConstructionReference};
use crate::container::{Container, OffsetBlockId};
use cadmpeg_core::decode::unique_index;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>")]
pub(in crate::native) struct SurfaceConstructionBranches(Vec<String>);

impl TryFrom<Vec<String>> for SurfaceConstructionBranches {
    type Error = &'static str;

    fn try_from(branches: Vec<String>) -> Result<Self, Self::Error> {
        if !(1..=255).contains(&branches.len()) {
            return Err("construction_branches must contain 1 through 255 branches");
        }
        Ok(Self(branches))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "operation_kind", rename_all = "snake_case")]
pub(in crate::native) enum SurfaceAllocationSources {
    Skin {
        construction_branches: SurfaceConstructionBranches,
    },
    StudioSurface {
        construction_branches: SurfaceConstructionBranches,
        post_branch_references: [String; 8],
    },
}

/// The complete ordered allocation, including envelope and branch storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(in crate::native) struct FeatureSurfaceConstructionPayload {
    pub(in crate::native) id: String,
    pub(in crate::native) operation_label: String,
    /// The fourteen common-envelope reference records in envelope slot order.
    pub(super) construction_references: [String; 14],
    #[serde(flatten)]
    pub(super) sources: SurfaceAllocationSources,
    #[serde(flatten)]
    pub(super) content: FeaturePayloadContent<Vec<FeaturePayloadBlock>>,
}

fn check_consecutive_block_ids<'a>(
    items: impl IntoIterator<Item = (&'a str, u32)>,
) -> Result<(), &'static str> {
    let mut iter = items.into_iter();
    let Some((first_id, first_index)) = iter.next() else {
        return Err("data_blocks must name one consecutive positive object-index run");
    };
    let Some(store) = OffsetBlockId::store(first_id) else {
        return Err("data_blocks must name one consecutive positive object-index run");
    };
    if first_index == 0 || first_id != OffsetBlockId::mint_in_store(store, first_index) {
        return Err("data_blocks must name one consecutive positive object-index run");
    }
    for (offset, (id, index)) in iter.enumerate() {
        let Some(expected) = offset
            .checked_add(1)
            .and_then(|step| u32::try_from(step).ok())
            .and_then(|step| first_index.checked_add(step))
        else {
            return Err("data_blocks must name one consecutive positive object-index run");
        };
        if index != expected || id != OffsetBlockId::mint_in_store(store, expected) {
            return Err("data_blocks must name one consecutive positive object-index run");
        }
    }
    Ok(())
}

fn push_branch_source_rows<'a>(
    branch: &'a FeatureSurfaceConstructionBranch,
    rows: &mut Vec<(&'a str, u32, u64)>,
) -> Option<()> {
    for ((token, block), offset) in branch
        .references
        .members()
        .as_slice()
        .iter()
        .zip(branch.references.member_offsets())
        .chain(std::iter::once((
            branch.references.terminal(),
            branch.references.terminal_offset(),
        )))
    {
        rows.push((block.as_deref()?, token.value(), offset));
    }
    Some(())
}

pub(super) fn group_by_operation<'a, T>(
    items: &'a [T],
    op: impl Fn(&'a T) -> &'a str,
) -> BTreeMap<&'a str, Vec<&'a T>> {
    let mut grouped = BTreeMap::<&'a str, Vec<&'a T>>::new();
    for item in items {
        grouped.entry(op(item)).or_default().push(item);
    }
    grouped
}

use super::has_dense_ordinals;

pub(in crate::native) fn check_byte_adjacent<E>(
    spans: impl IntoIterator<Item = Result<(u64, u64), E>>,
) -> bool {
    let mut prev: Option<(u64, u64)> = None;
    for span in spans {
        let Ok(span) = span else {
            return false;
        };
        if let Some((offset, len)) = prev {
            if offset.checked_add(len) != Some(span.0) {
                return false;
            }
        }
        prev = Some(span);
    }
    true
}

fn collect_ordered_references<'a, const N: usize>(
    group: Vec<&'a FeatureSurfaceConstructionReference>,
    rows: &mut Vec<(&'a str, u32, u64)>,
) -> Option<[&'a FeatureSurfaceConstructionReference; N]> {
    let group = super::dense_resolved_group(group, |r| r.ordinal, |r| r.data_block.as_deref())?;
    let array: [&FeatureSurfaceConstructionReference; N] = group.try_into().ok()?;
    for reference in array {
        rows.push((
            reference.data_block.as_deref()?,
            reference.token.value(),
            reference.source_offset,
        ));
    }
    Some(array)
}

impl<'de> Deserialize<'de> for FeatureSurfaceConstructionPayload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            id: String,
            operation_label: String,
            construction_references: [String; 14],
            #[serde(flatten)]
            sources: SurfaceAllocationSources,
            #[serde(flatten)]
            content: FeaturePayloadContent<Vec<FeaturePayloadBlock>>,
        }
        let wire = Wire::deserialize(deserializer)?;
        let (branches, post_count) = match &wire.sources {
            SurfaceAllocationSources::Skin {
                construction_branches,
            } => (construction_branches, 0),
            SurfaceAllocationSources::StudioSurface {
                construction_branches,
                ..
            } => (construction_branches, 8),
        };
        let blocks = wire.content.blocks();
        let minimum_blocks = branches
            .0
            .len()
            .checked_mul(2)
            .and_then(|branch_blocks| branch_blocks.checked_add(14))
            .and_then(|total| total.checked_add(post_count))
            .ok_or_else(|| {
                serde::de::Error::custom(
                    "data_blocks cannot omit envelope, branch or Studio post-branch storage",
                )
            })?;
        if blocks.len() < minimum_blocks {
            return Err(serde::de::Error::custom(
                "data_blocks cannot omit envelope, branch or Studio post-branch storage",
            ));
        }
        let first = blocks
            .first()
            .and_then(|block| OffsetBlockId::split(&block.id))
            .ok_or_else(|| {
                serde::de::Error::custom(
                    "data_blocks must name one consecutive positive object-index run",
                )
            })?;
        let first_index = first.1.parse::<u32>().map_err(serde::de::Error::custom)?;
        let expected_blocks = blocks
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let index = u32::try_from(i)
                    .ok()
                    .and_then(|offset| first_index.checked_add(offset))
                    .ok_or_else(|| {
                        serde::de::Error::custom(
                            "data_blocks must name one consecutive positive object-index run",
                        )
                    })?;
                Ok((b.id.as_str(), index))
            })
            .collect::<Result<Vec<(&str, u32)>, D::Error>>()?;
        check_consecutive_block_ids(expected_blocks).map_err(serde::de::Error::custom)?;
        if !check_byte_adjacent(
            blocks
                .iter()
                .map(|b| Ok::<_, ()>((b.source_offset, b.byte_len))),
        ) {
            return Err(serde::de::Error::custom(
                "block_source_offsets must form a byte-adjacent allocation",
            ));
        }
        Ok(Self {
            id: wire.id,
            operation_label: wire.operation_label,
            construction_references: wire.construction_references,
            sources: wire.sources,
            content: wire.content,
        })
    }
}

pub(in crate::native) fn feature_surface_construction_payloads(
    _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    container: &Container,
    references: &[FeatureSurfaceConstructionReference],
    operation_labels: &[FeatureOperationLabel],
    branches: &[FeatureSurfaceConstructionBranch],
    post_branch_references: &[FeatureSurfaceConstructionReference],
) -> Result<(Vec<FeatureSurfaceConstructionPayload>, usize), cadmpeg_core::CodecError> {
    let blocks = offset_data_block_bytes(container)?;
    let mut labels_by_id = BTreeMap::<&str, &str>::new();
    let mut conflicting_labels = std::collections::BTreeSet::<&str>::new();
    for label in operation_labels {
        let first = *labels_by_id
            .entry(label.id.as_str())
            .or_insert(label.value.as_str());
        if first != label.value.as_str() {
            conflicting_labels.insert(label.id.as_str());
        }
    }
    let envelopes_by_op = group_by_operation(references, |r| r.operation_label.as_str());
    let mut branches_by_op = group_by_operation(branches, |b| b.operation_label.as_str());
    let mut post_by_op = group_by_operation(post_branch_references, |r| r.operation_label.as_str());
    let mut output = Vec::new();
    'operation: for (operation_label, envelope_group) in envelopes_by_op {
        let Some(kind) = labels_by_id.get(operation_label) else {
            continue;
        };
        if !matches!(*kind, "SKIN" | "Studio Surface") {
            continue;
        }
        let mut source_rows = Vec::new();
        let Some(graph) = collect_ordered_references::<14>(envelope_group, &mut source_rows) else {
            continue;
        };
        let Some(mut owned_branches) = branches_by_op.remove(operation_label) else {
            continue;
        };
        owned_branches.sort_by_key(|a| a.ordinal());
        if owned_branches.is_empty()
            || !has_dense_ordinals(&owned_branches, FeatureSurfaceConstructionBranch::ordinal)
        {
            continue;
        }
        let mut branch_ids = Vec::with_capacity(owned_branches.len());
        for branch in owned_branches {
            branch_ids.push(branch.id.clone());
            if push_branch_source_rows(branch, &mut source_rows).is_none() {
                continue 'operation;
            }
        }
        let Ok(construction_branches) = SurfaceConstructionBranches::try_from(branch_ids) else {
            continue;
        };
        let sources = if *kind == "Studio Surface" {
            let Some(post_group) = post_by_op.remove(operation_label) else {
                continue;
            };
            let Some(post) = collect_ordered_references::<8>(post_group, &mut source_rows) else {
                continue;
            };
            SurfaceAllocationSources::StudioSurface {
                construction_branches,
                post_branch_references: post.map(|reference| reference.id.clone()),
            }
        } else {
            SurfaceAllocationSources::Skin {
                construction_branches,
            }
        };
        source_rows.sort_by_key(|a| a.2);
        if check_consecutive_block_ids(source_rows.iter().map(|&(block, index, _)| (block, index)))
            .is_err()
        {
            continue;
        }
        if !check_byte_adjacent(source_rows.iter().map(|&(block, _, _)| {
            blocks
                .get(block)
                .map(|(bytes, offset)| (*offset, cadmpeg_core::decode::u64_from_index(bytes.len())))
                .ok_or(())
        })) {
            continue 'operation;
        }
        let data_blocks: Vec<String> = source_rows
            .into_iter()
            .map(|(block, _, _)| block.to_owned())
            .collect();
        let Some(content) = FeaturePayloadContent::from_source(data_blocks, &blocks)? else {
            continue;
        };
        let Some((_, operation_key)) = operation_label.rsplit_once('#') else {
            continue;
        };
        output.push(FeatureSurfaceConstructionPayload {
            id: format!("nx:feature-history:surface-construction-payload#{operation_key}"),
            operation_label: operation_label.to_owned(),
            construction_references: graph.map(|reference| reference.id.clone()),
            sources,
            content,
        });
    }
    Ok((output, conflicting_labels.len()))
}

/// The records that `ids` name, when each belongs to `op` and they stand in
/// ordinal order from zero.
fn owned_in_order<'a, T>(
    by_id: &std::collections::HashMap<&str, Option<&'a T>>,
    ids: &[String],
    owned: impl Fn(&'a T) -> bool,
    ordinal: impl Fn(&T) -> u32,
) -> Option<Vec<&'a T>> {
    let records = ids
        .iter()
        .map(|id| {
            by_id
                .get(id.as_str())
                .copied()
                .flatten()
                .filter(|r| owned(r))
        })
        .collect::<Option<Vec<_>>>()?;
    has_dense_ordinals(&records, ordinal).then_some(records)
}

fn push_surface_references<'a>(
    by_id: &std::collections::HashMap<&str, Option<&'a FeatureSurfaceConstructionReference>>,
    op: &str,
    ids: &[String],
    rows: &mut Vec<(&'a str, u32, u64)>,
) -> Option<()> {
    for reference in owned_in_order(by_id, ids, |r| r.operation_label == op, |r| r.ordinal)? {
        rows.push((
            reference.data_block.as_deref()?,
            reference.token.value(),
            reference.source_offset,
        ));
    }
    Some(())
}

pub(in crate::native) fn admit_surface_allocations(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> Result<(), cadmpeg_ir::native::NativeConvertError> {
    use cadmpeg_ir::native::NativeConvertError;
    let fail = || {
        NativeConvertError::InvalidCollection("surface allocation must match its complete ordered reference graph and physical blocks".into())
    };
    if namespace
        .arenas()
        .get("feature_surface_construction_payloads")
        .is_none_or(Vec::is_empty)
    {
        return Ok(());
    }
    let labels =
        namespace.arena_as_for_decode::<FeatureOperationLabel>(ctx, "feature_operation_labels")?;
    let envelopes = namespace.arena_as_for_decode::<FeatureSurfaceConstructionReference>(
        ctx,
        "feature_surface_construction_references",
    )?;
    let post = namespace.arena_as_for_decode::<FeatureSurfaceConstructionReference>(
        ctx,
        "feature_studio_post_branch_references",
    )?;
    let branches = namespace.arena_as_for_decode::<FeatureSurfaceConstructionBranch>(
        ctx,
        "feature_surface_construction_branches",
    )?;
    let blocks = namespace
        .arenas()
        .get("data_blocks")
        .map_or(&[][..], Vec::as_slice);
    let labels_by_id = unique_index(labels.iter().map(|l| (l.id.as_str(), l.value.as_str())));
    let envelopes_by_id = unique_index(envelopes.iter().map(|r| (r.id.as_str(), r)));
    let post_by_id = unique_index(post.iter().map(|r| (r.id.as_str(), r)));
    let branches_by_id = unique_index(branches.iter().map(|b| (b.id.as_str(), b)));
    let blocks_by_id = unique_index(blocks.iter().map(|b| (b.id(), b)));
    let envelope_counts = group_by_operation(&envelopes, |r| r.operation_label.as_str());
    let post_counts = group_by_operation(&post, |r| r.operation_label.as_str());
    let branch_counts = group_by_operation(&branches, |b| b.operation_label.as_str());
    for payload in namespace.arena_iter_as_for_decode::<FeatureSurfaceConstructionPayload>(
        ctx,
        "feature_surface_construction_payloads",
    ) {
        let payload = payload?;
        let kind = match &payload.sources {
            SurfaceAllocationSources::Skin { .. } => "SKIN",
            SurfaceAllocationSources::StudioSurface { .. } => "Studio Surface",
        };
        let op = payload.operation_label.as_str();
        let Some(Some(label_value)) = labels_by_id.get(op) else {
            return Err(fail());
        };
        if *label_value != kind {
            return Err(fail());
        }
        let expected_post = if kind == "Studio Surface" { 8 } else { 0 };
        if envelope_counts.get(op).map_or(0, Vec::len) != 14
            || post_counts.get(op).map_or(0, Vec::len) != expected_post
        {
            return Err(fail());
        }
        let mut rows = Vec::new();
        push_surface_references(
            &envelopes_by_id,
            op,
            &payload.construction_references,
            &mut rows,
        )
        .ok_or_else(fail)?;
        let owned_branches = match &payload.sources {
            SurfaceAllocationSources::Skin {
                construction_branches,
            } => construction_branches,
            SurfaceAllocationSources::StudioSurface {
                construction_branches,
                post_branch_references,
            } => {
                push_surface_references(&post_by_id, op, post_branch_references, &mut rows)
                    .ok_or_else(fail)?;
                construction_branches
            }
        };
        if branch_counts.get(op).map_or(0, Vec::len) != owned_branches.0.len() {
            return Err(fail());
        }
        for branch in owned_in_order(
            &branches_by_id,
            &owned_branches.0,
            |b| b.operation_label == op,
            FeatureSurfaceConstructionBranch::ordinal,
        )
        .ok_or_else(fail)?
        {
            push_branch_source_rows(branch, &mut rows).ok_or_else(fail)?;
        }
        rows.sort_by_key(|a| a.2);
        if rows.len() != payload.content.blocks().len() {
            return Err(fail());
        }
        for (row, physical) in rows.iter().zip(payload.content.blocks()) {
            if row.0 != physical.id {
                return Err(fail());
            }
            let Some(Some(block)) = blocks_by_id.get(physical.id.as_str()) else {
                return Err(fail());
            };
            let fields = block.fields()?;
            if fields
                .get("block_ordinal")
                .and_then(serde_json::Value::as_u64)
                != Some(u64::from(row.1))
                || fields
                    .get("source_offset")
                    .and_then(serde_json::Value::as_u64)
                    != Some(physical.source_offset)
                || fields.get("byte_len").and_then(serde_json::Value::as_u64)
                    != Some(physical.byte_len)
            {
                return Err(fail());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{feature_surface_construction_payloads, FeatureSurfaceConstructionPayload};
    use crate::test_support::decode_prt;
    use crate::test_support::native_findings;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    fn allocation(bytes: Vec<u8>, expected_blocks: usize, kind: &str) {
        crate::test_support::with_decode_context(|ctx| {
            let container = crate::container::scan_bytes(bytes).unwrap();
            let references =
                super::super::construction_records::feature_surface_construction_references(
                    &container,
                )
                .unwrap();
            let labels = super::super::feature_operation_labels(&container).unwrap();
            let branches = super::super::surface_branches::feature_surface_construction_branches(
                ctx, &container,
            )
            .unwrap();
            let post = super::super::construction_records::feature_studio_post_branch_references(
                ctx, &container,
            )
            .unwrap();
            let run = |refs: &[_], branch: &[_], post: &[_]| {
                feature_surface_construction_payloads(ctx, &container, refs, &labels, branch, post)
                    .unwrap()
                    .0
            };
            let payloads = run(&references, &branches, &post);
            assert_eq!(payloads.len(), 1);
            let payload = &payloads[0];
            assert_eq!(
                payload.content.byte_len(),
                u64::try_from(expected_blocks).unwrap()
            );
            let ids = payload.content.block_ids().collect::<Vec<_>>();
            assert_eq!(ids.len(), expected_blocks);
            for (index, id) in ids.iter().enumerate() {
                assert!(id.ends_with(&format!(":block#{}", index + 1)));
            }
            let value = json::to_value(payload).unwrap();
            assert_eq!(value["operation_kind"], kind);
            assert_eq!(
                json::from_value::<FeatureSurfaceConstructionPayload>(value.clone()).unwrap(),
                *payload
            );
            let mut bad = value.clone();
            bad["block_source_offsets"][1] = cadmpeg_core::json!(0);
            assert!(json::from_value::<FeatureSurfaceConstructionPayload>(bad).is_err());
            let mut bad = value.clone();
            bad["data_blocks"][1] = bad["data_blocks"][0].clone();
            assert!(json::from_value::<FeatureSurfaceConstructionPayload>(bad).is_err());
            let mut bad = value.clone();
            for field in [
                "data_blocks",
                "block_payload_offsets",
                "block_byte_lengths",
                "block_source_offsets",
            ] {
                bad[field].as_array_mut().unwrap().pop();
            }
            bad["byte_len"] = cadmpeg_core::json!(expected_blocks - 1);
            assert!(json::from_value::<FeatureSurfaceConstructionPayload>(bad).is_err());
            assert!(
                json::from_value::<FeatureSurfaceConstructionPayload>(with_member(
                    &value,
                    "construction_branches",
                    cadmpeg_core::json!([])
                ))
                .is_err()
            );
            if kind == "studio_surface" {
                let mut bad = value.clone();
                bad.as_object_mut()
                    .unwrap()
                    .remove("post_branch_references");
                assert!(json::from_value::<FeatureSurfaceConstructionPayload>(bad).is_err());
                assert!(run(&references, &branches, &post[..7]).is_empty());
            }
            assert!(run(&references[..13], &branches, &post).is_empty());
            assert!(run(&references, &branches[1..], &post).is_empty());
            let mut unresolved = references.clone();
            unresolved[0].data_block = None;
            assert!(run(&unresolved, &branches, &post).is_empty());
            let mut repeated = references.clone();
            repeated[1].token = repeated[0].token;
            repeated[1].data_block = repeated[0].data_block.clone();
            assert!(run(&repeated, &branches, &post).is_empty());
        });
    }

    #[test]
    fn native_surface_admission_checks_complete_graph_and_physical_metadata() {
        let result = decode_prt(crate::test_support::studio_surface::prt());
        let (mut ir, _, _) = result.into_parts();
        crate::test_support::with_decode_context(|ctx| {
            assert!(native_findings(ctx, &ir).is_empty());
            let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx"));
            let original =
                json::to_value(&namespace.arenas()["feature_surface_construction_payloads"][0])
                    .unwrap();
            let mut surplus = original.clone();
            let start = surplus["block_source_offsets"][27].as_u64().unwrap();
            for (field, value) in [
                (
                    "data_blocks",
                    cadmpeg_core::json!("nx:om-data-blocks-0:block#29"),
                ),
                ("block_byte_lengths", cadmpeg_core::json!(1)),
                ("block_payload_offsets", cadmpeg_core::json!(28)),
                ("block_source_offsets", cadmpeg_core::json!(start + 1)),
            ] {
                surplus[field].as_array_mut().unwrap().push(value);
            }
            surplus["byte_len"] = cadmpeg_core::json!(29);
            assert!(json::from_value::<FeatureSurfaceConstructionPayload>(surplus.clone()).is_ok());
            namespace
                .set_arena(ctx, "feature_surface_construction_payloads", &[surplus])
                .unwrap();
            assert!(super::admit_surface_allocations(ctx, namespace).is_err());
            for field in [
                "construction_references",
                "construction_branches",
                "post_branch_references",
            ] {
                let mut bad = original.clone();
                bad[field][0] = bad[field][1].clone();
                namespace
                    .set_arena(ctx, "feature_surface_construction_payloads", &[bad])
                    .unwrap();
                assert!(super::admit_surface_allocations(ctx, namespace).is_err());
            }
            let mut shifted = original.clone();
            for offset in shifted["block_source_offsets"].as_array_mut().unwrap() {
                *offset = cadmpeg_core::json!(offset.as_u64().unwrap() + 1);
            }
            namespace
                .set_arena(ctx, "feature_surface_construction_payloads", &[shifted])
                .unwrap();
            assert!(super::admit_surface_allocations(ctx, namespace).is_err());
            namespace
                .set_arena(ctx, "feature_surface_construction_payloads", &[original])
                .unwrap();
            assert!(native_findings(ctx, &ir).is_empty());
        });
    }

    #[test]
    fn complete_surface_allocation_includes_branch_and_post_branch_storage() {
        allocation(
            crate::test_support::studio_surface::prt(),
            28,
            "studio_surface",
        );
        allocation(crate::test_support::studio_surface::skin_prt(), 20, "skin");
    }

    #[test]
    fn conflicting_duplicate_operation_labels_keep_first_and_report_count() {
        let bytes = crate::test_support::studio_surface::prt();
        crate::test_support::with_decode_context(|ctx| {
            let container = crate::container::scan_bytes(bytes).unwrap();
            let references =
                super::super::construction_records::feature_surface_construction_references(
                    &container,
                )
                .unwrap();
            let mut labels = super::super::feature_operation_labels(&container).unwrap();
            let branches = super::super::surface_branches::feature_surface_construction_branches(
                ctx, &container,
            )
            .unwrap();
            let post = super::super::construction_records::feature_studio_post_branch_references(
                ctx, &container,
            )
            .unwrap();
            let mut conflicting = labels[0].clone();
            conflicting.value = "SKIN".to_owned();
            labels.push(conflicting);
            let (payloads, conflict_count) = feature_surface_construction_payloads(
                ctx,
                &container,
                &references,
                &labels,
                &branches,
                &post,
            )
            .unwrap();
            assert_eq!(payloads.len(), 1);
            assert_eq!(conflict_count, 1);
            assert_eq!(
                json::to_value(&payloads[0]).unwrap()["operation_kind"],
                "studio_surface"
            );
        });
    }
}
