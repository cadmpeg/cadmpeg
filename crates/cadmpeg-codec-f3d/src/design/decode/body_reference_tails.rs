// SPDX-License-Identifier: Apache-2.0
//! Frame whole-body reference tails by stable `MetaStream` registration.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::bytes::{is_guid_relaxed, lp_ascii_filtered_view, lp_utf16_bounded, take_reference};
use crate::container::ContainerScan;
use crate::layout::body_reference_persistent_pair as persistent_pair;
use crate::layout::body_reference_tail_prefix as fixed_prefix;
use crate::layout::recipe_selection_v2_prefix as recipe_v2;
use crate::layout::recipe_selection_v3_prefix as recipe_v3;
use crate::loss::named_records::NamedRecords;
use crate::metastream::{primary_record_frames, PrimaryRecordFrame};
use crate::records::body_reference_tail::{
    BodyTailReference, DesignBodyReferenceTail, DesignBodyReferenceTailWire,
};
use crate::records::entity_header::SegmentTypeData;
use crate::records::feature::combine::DesignCombineBodyNode;
use crate::records::references::DesignClassTag;

mod tail;

const TYPE_GUID: &str = "9716F783-676D-42E0-93F9-EBF273E7C035";
const RECIPE_SELECTION_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const BASE_GUID: &str = "6144EA59-3ACA-4172-9F14-A6531E94D69B";

pub(crate) struct DecodedTails {
    pub(crate) records: Vec<DesignBodyReferenceTail>,
    /// The records without an admitted frame.
    pub(crate) unparsed: NamedRecords,
    /// The body browser nodes that the second reference run of each tail
    /// names, for tails whose every second reference names one.
    pub(crate) nodes: Vec<TailBodyNodes>,
    pub(crate) given_up: Vec<crate::design::decode::record::GivenUpFrame>,
}

impl DecodedTails {
    /// The loss of the records without an admitted frame.
    pub(crate) fn untyped_loss(&self) -> Option<cadmpeg_ir::report::loss::LossNote> {
        (!self.unparsed.is_empty()).then(|| {
            crate::loss::F3dLossCode::BodyReferenceTailUntyped.note_records(
                &self.unparsed,
                "whole-body reference tail(s) remain source-only because no complete standard reference-run frame was admitted.",
            )
        })
    }
}

/// The body browser nodes that the second reference run of one body-reference
/// tail names, in run order. Node `n` is the record that the `n`th second
/// reference of the tail targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TailBodyNodes {
    /// Identity of the tail record.
    pub(crate) tail_id: String,
    /// Record index of the tail.
    pub(crate) tail_record_index: u64,
    pub(crate) nodes: Vec<DesignCombineBodyNode>,
}

fn reference(view: &mut View<'_>) -> Option<()> {
    let mut cursor = view.position().checked_sub(view.start())?;
    take_reference(view.window(), &mut cursor)?;
    view.seek(view.start().checked_add(cursor)?)
}

/// Skip an LP-UTF16 UUID of 36 code units. With `braced`, the UUID can also
/// be 38 code units that enclose the 36 in `{` and `}`.
fn uuid(view: &mut View<'_>, braced: bool) -> Option<()> {
    let (value, end) = lp_utf16_bounded(view.unread(), 0, 36..=38)?;
    let inner = match value
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        Some(inner) if braced => inner,
        _ => value.as_str(),
    };
    if inner.len() != 36 || !is_guid_relaxed(inner) {
        return None;
    }
    view.skip(end)
}

/// Skip the indexed header of `frame`, a record of the type at `type_ordinal`.
fn indexed_header(
    view: &mut View<'_>,
    frame: PrimaryRecordFrame,
    type_ordinal: usize,
) -> Option<()> {
    let (class, end) = lp_ascii_filtered_view(view.unread(), 0, 3..=3, u8::is_ascii_digit)?;
    let class = DesignClassTag::try_from(class.to_owned()).ok()?;
    if class.dynamic_ordinal() != Some(type_ordinal) {
        return None;
    }
    view.skip(end)?;
    (u64::from(view.u32_le()?) == frame.entity_id).then_some(())
}

/// Skip the nested record reference, the asset and context UUIDs, and the
/// words around them. The reference names a record that stands one of
/// `distances` after the record of `frame`.
fn context(
    view: &mut View<'_>,
    frame: PrimaryRecordFrame,
    distances: std::ops::RangeInclusive<u64>,
) -> Option<()> {
    let mut cursor = view.position().checked_sub(view.start())?;
    let nested = take_reference(view.window(), &mut cursor)?.into_local()?.0;
    if !distances.contains(&nested.checked_sub(frame.entity_id)?) {
        return None;
    }
    view.seek(view.start().checked_add(cursor)?)?;
    if view.u32_le()? != 1 {
        return None;
    }
    uuid(view, false)?;
    uuid(view, true)?;
    (view.u32_le()? == 2).then_some(())
}

fn prefix(mut view: View<'_>, frame: PrimaryRecordFrame, type_ordinal: usize) -> Option<View<'_>> {
    indexed_header(&mut view, frame, type_ordinal)?;
    if view.take(fixed_prefix::REFERENCE_COUNT - fixed_prefix::ZERO_PREFIX)?
        != [0; fixed_prefix::REFERENCE_COUNT - fixed_prefix::ZERO_PREFIX]
    {
        return None;
    }
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), persistent_pair::LEN)?.get();
    view.skip(count.checked_mul(persistent_pair::LEN)?)?;
    context(&mut view, frame, 2..=3)?;
    Some(view)
}

/// The flag byte and the second reference run of a recipe selection of type
/// version `version`.
fn recipe_selection_nodes(
    mut view: View<'_>,
    frame: PrimaryRecordFrame,
    type_ordinal: usize,
    version: u32,
) -> Option<(bool, tail::ReferenceRunSpan)> {
    indexed_header(&mut view, frame, type_ordinal)?;
    let zeros = match version {
        2 => recipe_v2::FLAG_BYTE - recipe_v2::ZERO_RUN,
        3 => recipe_v3::FLAG_BYTE - recipe_v3::ZERO_RUN,
        _ => return None,
    };
    if view.take(zeros)?.iter().any(|byte| *byte != 0) {
        return None;
    }
    let flag = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    context(&mut view, frame, 3..=3)?;
    tail::runs(&mut view).map(|(_, _, second)| (flag, second))
}

fn references(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    span: tail::ReferenceRunSpan,
) -> Result<Vec<BodyTailReference>, CodecError> {
    let start = usize::try_from(span.start)
        .map_err(|_| CodecError::malformed("body-tail reference start exceeds usize"))?;
    let end = usize::try_from(span.end)
        .map_err(|_| CodecError::malformed("body-tail reference end exceeds usize"))?;
    let mut view = root
        .child(start, end)
        .ok_or_else(|| CodecError::malformed("body-tail reference run is outside its source"))?;
    let count = view
        .counted(u64::from(span.count.value), 1)
        .ok_or_else(|| CodecError::malformed("body-tail reference count exceeds its run"))?;
    let mut values =
        ctx.alloc_filled_bounded(count, BodyTailReference::null(), "body-tail references")?;
    for value in &mut values {
        let start = view.position();
        reference(&mut view)
            .ok_or_else(|| CodecError::malformed("body-tail reference is incomplete"))?;
        let end = view.position();
        let bytes = root
            .child(start, end)
            .ok_or_else(|| CodecError::malformed("body-tail reference is outside its source"))?;
        let mut encoding = ctx.alloc_filled(bytes.remaining(), 0u8, "body-tail reference bytes")?;
        encoding.copy_from_slice(bytes.unread());
        *value = BodyTailReference::new(u64_from_index(start), encoding)
            .map_err(CodecError::Malformed)?;
    }
    Ok(values)
}

/// Whether `kind` is the type `guid` of the selection family.
fn is_selection(kind: &SegmentTypeData, guid: &str) -> bool {
    kind.type_guid.as_str().eq_ignore_ascii_case(guid)
        && kind
            .base_type_guid
            .value()
            .is_some_and(|guid| guid.as_str().eq_ignore_ascii_case(BASE_GUID))
        && kind.module == "Fusion"
}

/// Whether `kind` is the whole-body selection.
pub(super) fn is_selection_type(kind: &SegmentTypeData) -> bool {
    is_selection(kind, TYPE_GUID) && kind.version == 1
}

/// Whether `kind` is a recipe selection of a version whose layout is known.
fn is_recipe_selection_type(kind: &SegmentTypeData) -> bool {
    is_selection(kind, RECIPE_SELECTION_GUID) && matches!(kind.version, 2 | 3)
}

/// Visit each framed selection record of a type that `selects` admits with the
/// flag byte of a recipe selection, which is false for a whole-body selection,
/// and the local targets of its second reference run. A record outside this
/// frame form is skipped.
pub(super) fn for_each_selection(
    root: View<'_>,
    meta: &crate::metastream::MetaStream,
    frames: &std::collections::HashMap<u64, PrimaryRecordFrame>,
    selects: impl Fn(&SegmentTypeData) -> bool,
    mut visit: impl FnMut(PrimaryRecordFrame, bool, &[u64]),
) {
    for (ordinal, kind) in meta.types.iter().enumerate() {
        if !selects(kind) {
            continue;
        }
        for entity in kind.entities.values() {
            let Some(frame) = frames.get(entity).copied() else {
                continue;
            };
            let targets = root
                .child(frame.start, frame.member_end)
                .and_then(|view| {
                    if is_recipe_selection_type(kind) {
                        recipe_selection_nodes(view, frame, ordinal, kind.version)
                    } else {
                        let fields = tail::parse(prefix(view, frame, ordinal)?, false)?;
                        Some((false, fields.second))
                    }
                })
                .and_then(|(flag, second)| Some((flag, local_targets(root, second)?)));
            if let Some((flag, targets)) = targets {
                visit(frame, flag, &targets);
            }
        }
    }
}

fn local_targets(root: View<'_>, span: tail::ReferenceRunSpan) -> Option<Vec<u64>> {
    let run = root.child(
        usize::try_from(span.start).ok()?,
        usize::try_from(span.end).ok()?,
    )?;
    let mut cursor = 0;
    let mut targets = Vec::new();
    while cursor < run.remaining() {
        targets.push(take_reference(run.window(), &mut cursor)?.into_local()?.0);
    }
    Some(targets)
}

/// The body browser nodes that a selection record names.
pub(crate) struct SelectionNodes {
    pub(crate) nodes: Vec<DesignCombineBodyNode>,
    /// The flag byte of a recipe selection.
    pub(crate) flag: bool,
}

/// Map each `9716F783` whole-body selection record and each `5662F619` recipe
/// selection record in `meta`/`bulk` whose second reference run consists solely of body browser nodes to those nodes.
pub(crate) fn decode_stream_selection_nodes(
    meta: &crate::metastream::MetaStream,
    bulk: &[u8],
) -> Result<std::collections::HashMap<u64, SelectionNodes>, CodecError> {
    let frames = primary_record_frames(meta, bulk.len())?;
    let nodes = super::body_consumers::entities_of(meta, |guid| {
        crate::records::presentation::BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
    });
    let by_entity: std::collections::HashMap<_, _> = frames
        .into_iter()
        .map(|frame| (frame.entity_id, frame))
        .collect();
    let root = View::over_retained(bulk);
    let mut out = std::collections::HashMap::new();
    let selects =
        |kind: &SegmentTypeData| is_selection_type(kind) || is_recipe_selection_type(kind);
    for_each_selection(root, meta, &by_entity, selects, |frame, flag, targets| {
        let resolved = targets
            .iter()
            .map(|target| {
                if !nodes.contains(target) {
                    return None;
                }
                let node_frame = by_entity.get(target).copied()?;
                let node = super::body_consumers::node_references(root.window(), node_frame)?;
                let (body, creator) = (node.entity, node.creating_scope?);
                Some(DesignCombineBodyNode {
                    record_index: u32::try_from(*target).ok()?,
                    body_entity_suffix: u32::try_from(body).ok()?,
                    creating_scope_record_index: u32::try_from(creator).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>();
        if let Some(nodes) = resolved {
            if !nodes.is_empty() {
                out.insert(frame.entity_id, SelectionNodes { nodes, flag });
            }
        }
    });
    Ok(out)
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<DecodedTails, CodecError> {
    let mut result = DecodedTails {
        records: Vec::new(),
        unparsed: NamedRecords::default(),
        nodes: Vec::new(),
        given_up: Vec::new(),
    };
    for entry in &scan.entries {
        let Some(prefix_name) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let Some(meta_view) = scan.entry_view(&entry.name) else {
            continue;
        };
        if !meta_view
            .window()
            .windows(TYPE_GUID.len())
            .any(|bytes| bytes.eq_ignore_ascii_case(TYPE_GUID.as_bytes()))
        {
            continue;
        }
        let meta = scan.parsed_metastream(&entry.name)?;
        let bulk_name = format!("{prefix_name}BulkStream.dat");
        let Some(root) = scan.entry_view(&bulk_name) else {
            continue;
        };
        let frames = primary_record_frames(&meta, root.remaining())?;
        let nodes = super::body_consumers::entities_of(&meta, |guid| {
            crate::records::presentation::BROWSER_NODE_TYPE_GUID.eq_ignore_ascii_case(guid)
        });
        let by_entity: std::collections::HashMap<_, _> = frames
            .into_iter()
            .map(|frame| (frame.entity_id, frame))
            .collect();
        for (ordinal, kind) in meta.types.iter().enumerate() {
            if !is_selection_type(kind) {
                continue;
            }
            for entity in kind.entities.values() {
                let Some(frame) = by_entity.get(entity).copied() else {
                    result
                        .unparsed
                        .push(&format!("record {entity} of {bulk_name}"));
                    continue;
                };
                let fields = root
                    .child(frame.start, frame.member_end)
                    .and_then(|view| prefix(view, frame, ordinal))
                    .and_then(|view| {
                        tail::parse(view, bulk_name.starts_with("SimGenerativeModelSubtype/"))
                    });
                let Some(fields) = fields else {
                    result
                        .unparsed
                        .push(&format!("record {entity} of {bulk_name}"));
                    continue;
                };
                let second_body_nodes = local_targets(root, fields.second)
                    .and_then(|targets| {
                        targets
                            .iter()
                            .map(|target| {
                                if !nodes.contains(target) {
                                    return None;
                                }
                                let frame = by_entity.get(target).copied()?;
                                let node =
                                    super::body_consumers::node_references(root.window(), frame)?;
                                let (body, creator) = (node.entity, node.creating_scope?);
                                Some(DesignCombineBodyNode {
                                    record_index: u32::try_from(*target).ok()?,
                                    body_entity_suffix: u32::try_from(body).ok()?,
                                    creating_scope_record_index: u32::try_from(creator).ok()?,
                                })
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                    .unwrap_or_default();
                let Some(record) = crate::design::decode::record::recover_frame(
                    (|| -> Result<DesignBodyReferenceTail, CodecError> {
                        DesignBodyReferenceTail::try_from(DesignBodyReferenceTailWire {
                            id: super::text::design_record_id(
                                &bulk_name,
                                ":design-body-reference-tail#",
                                u64_from_index(frame.start),
                            ),
                            record_index: *entity,
                            byte_offset: u64_from_index(frame.start),
                            serialization_form: fields.form,
                            first_count_offset: fields.first.count.offset,
                            first_references: references(ctx, root, fields.first)?,
                            second_count_offset: fields.second.count.offset,
                            second_references: references(ctx, root, fields.second)?,
                            extra_zero: fields.extra_zero,
                            trailing_form: fields.trailing,
                        })
                        .map_err(CodecError::Malformed)
                    })(),
                    &mut result.given_up,
                    cadmpeg_ir::unknown::part::Cause::Unreadable,
                    crate::design::decode::record::RecordFrame::new(
                        &bulk_name,
                        frame.start,
                        frame.end,
                    ),
                    format_args!("Body reference tail record {entity} in {bulk_name}"),
                )?
                else {
                    continue;
                };
                if !second_body_nodes.is_empty() {
                    result.nodes.push(TailBodyNodes {
                        tail_id: record.id.clone(),
                        tail_record_index: record.record_index,
                        nodes: second_body_nodes,
                    });
                }
                result.records.push(record);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
