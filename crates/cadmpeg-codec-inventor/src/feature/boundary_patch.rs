// SPDX-License-Identifier: Apache-2.0
//! Boundary Patch features
//! ([spec §13.14](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1314-boundary-patch)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;

use super::operation::{Operation, PatchRead};
use super::result::FeatureResult;
use super::{BoundaryProfile, PmDcFeature, ProjectionIndex};
use crate::label::{ClassId, PmDcFeatureLabel};
use crate::pmdc::{
    content_header, flags_extension, reference_list, state_content_header, PmDcReference,
};
use crate::reader::Cursor;
use crate::records::RseRecordTable;

pub(crate) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x8f, 0xbf, 0x94, 0x8a, 0x9a, 0x40, 0x7b, 0xc5, 0xf5, 0x3d, 0xce, 0xae, 0xad, 0xac, 0x7b, 0x53,
]));

pub(super) const LOOP_SET_TYPE: [u8; 16] = [
    0x96, 0x8d, 0x2b, 0x8b, 0x0e, 0x4e, 0x90, 0x10, 0xa6, 0xbb, 0xde, 0x8f, 0xad, 0xdd, 0x90, 0x97,
];
const CONDITION_GROUP_TYPE: [u8; 16] = [
    0x9a, 0x27, 0x45, 0xf1, 0xd6, 0x47, 0xc2, 0xf8, 0x0d, 0x3a, 0x41, 0x90, 0xff, 0x83, 0x1c, 0x3f,
];
const LOOP_TYPE: [u8; 16] = [
    0x35, 0x52, 0x0e, 0xd3, 0x46, 0x47, 0x49, 0x45, 0x1d, 0x45, 0x06, 0x88, 0xbc, 0xb4, 0x04, 0xfb,
];
const EDGE_HOLDER_TYPE: [u8; 16] = [
    0xbf, 0x58, 0x4c, 0x32, 0xf9, 0x44, 0x00, 0x0f, 0x52, 0xaa, 0x82, 0xae, 0xed, 0x0b, 0x15, 0x4c,
];
const SELECTOR_HOLDER_TYPE: [u8; 16] = [
    0xd7, 0xb7, 0x4e, 0x42, 0xd1, 0x11, 0x44, 0xb5, 0x00, 0x08, 0x2f, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
const SELECTOR_WRAPPER_TYPE: [u8; 16] = [
    0x69, 0x78, 0x27, 0xa3, 0xd1, 0x11, 0x90, 0x96, 0x00, 0x08, 0x26, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
const EDGE_SELECTOR_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d13);

const CURVE_ENTITY_TYPE: u32 = 2;

pub(super) const KIND: &str = "BoundaryPatch";

const PROFILE_SLOT: usize = 0;
const LOOP_SLOT: usize = 1;
const ZERO_PARAM_SLOT: usize = 3;
pub(super) const RESULT_SLOT: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoopEdge {
    pub(crate) associative_id: u32,
    pub(crate) start_vertex: u32,
    pub(crate) end_vertex: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EdgeLoop {
    pub(crate) sketch_ordinal: u32,
    pub(crate) edges: Vec<LoopEdge>,
}

fn has_profile_form(source: &PmDcFeature) -> bool {
    let slots = source.properties.references();
    slots.len() == 6
        && slots.iter().enumerate().all(|(slot, reference)| {
            (reference.index() != 0) == [PROFILE_SLOT, RESULT_SLOT].contains(&slot)
        })
}

fn has_loop_form(source: &PmDcFeature) -> bool {
    let slots = source.properties.references();
    slots.len() == 6
        && slots.iter().enumerate().all(|(slot, reference)| {
            (reference.index() != 0) == [LOOP_SLOT, ZERO_PARAM_SLOT, RESULT_SLOT].contains(&slot)
        })
}

pub(crate) fn collect_loops(
    token: &str,
    version: u8,
    table: &RseRecordTable<'_>,
    out: &mut HashMap<(String, u32), EdgeLoop>,
) {
    let mut by_ordinal = HashMap::with_capacity(table.records.len());
    for record in &table.records {
        by_ordinal
            .entry(record.ordinal)
            .or_insert_with(Vec::new)
            .push(record);
    }
    let unique = |reference: PmDcReference, expected: [u8; 16]| {
        let ordinal = reference.record_ordinal()?;
        let [record] = by_ordinal.get(&ordinal)?.as_slice() else {
            return None;
        };
        (record.type_id == expected).then_some(*record)
    };
    let mut holders_by_selection: HashMap<u32, Vec<(PmDcReference, PmDcReference)>> =
        HashMap::new();
    for record in &table.records {
        if record.type_id != SELECTOR_HOLDER_TYPE {
            continue;
        }
        let Some((selector_wrapper, sketch_ref, selection_ref)) =
            parse_selector_holder(record.payload, version)
        else {
            continue;
        };
        let Some(selection_ordinal) = selection_ref.record_ordinal() else {
            continue;
        };
        holders_by_selection
            .entry(selection_ordinal)
            .or_default()
            .push((selector_wrapper, sketch_ref));
    }
    for record in &table.records {
        if record.type_id != LOOP_SET_TYPE {
            continue;
        }
        if let Some(edge_loop) =
            parse_edge_loop_chain(record.payload, version, &unique, &holders_by_selection)
        {
            out.insert((token.to_owned(), record.ordinal), edge_loop);
        }
    }
}

fn parse_edge_loop_chain<'a: 'b, 'b>(
    payload: View<'a>,
    version: u8,
    unique: &impl Fn(PmDcReference, [u8; 16]) -> Option<&'b crate::records::RseRecordFrame<'a>>,
    holders_by_selection: &HashMap<u32, Vec<(PmDcReference, PmDcReference)>>,
) -> Option<EdgeLoop> {
    let group_ref = parse_single_ref_property(payload, version, "loop set")?;
    let group_rec = unique(group_ref, CONDITION_GROUP_TYPE)?;
    let loop_ref = parse_condition_group(group_rec.payload, version)?;
    let loop_rec = unique(loop_ref, LOOP_TYPE)?;
    let holder_refs = parse_loop(loop_rec.payload, version)?;
    if holder_refs.len() < 2 {
        return None;
    }
    let mut sketch_ordinal = None;
    let mut edges = Vec::with_capacity(holder_refs.len());
    for holder_ref in holder_refs {
        let holder_rec = unique(holder_ref, EDGE_HOLDER_TYPE)?;
        let selection_ref = parse_edge_holder(holder_rec.payload, version)?;
        let selection_ordinal = selection_ref.record_ordinal()?;
        let [(wrapper_ref, holder_sketch_ref)] =
            holders_by_selection.get(&selection_ordinal)?.as_slice()
        else {
            return None;
        };
        let wrapper_rec = unique(*wrapper_ref, SELECTOR_WRAPPER_TYPE)?;
        let selector_ref = parse_selector_wrapper(wrapper_rec.payload, version)?;
        let selector_rec = unique(selector_ref, EDGE_SELECTOR_TYPE)?;
        let (edge, edge_sketch_ref) = parse_edge_selector(selector_rec.payload, version)?;
        let edge_sketch = edge_sketch_ref.record_ordinal()?;
        if holder_sketch_ref.record_ordinal() != Some(edge_sketch) {
            return None;
        }
        match sketch_ordinal {
            None => sketch_ordinal = Some(edge_sketch),
            Some(existing) if existing != edge_sketch => return None,
            Some(_) => {}
        }
        edges.push(edge);
    }
    if !is_simple_closed_loop(&edges) {
        return None;
    }
    Some(EdgeLoop {
        sketch_ordinal: sketch_ordinal?,
        edges,
    })
}

fn is_simple_closed_loop(edges: &[LoopEdge]) -> bool {
    let Some((first, rest)) = edges.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let mut seen_edges = HashSet::with_capacity(edges.len());
    let mut seen_starts = HashSet::with_capacity(edges.len());
    for (edge, next) in edges.iter().zip(rest.iter().chain(std::iter::once(first))) {
        if edge.end_vertex != next.start_vertex
            || edge.start_vertex == edge.end_vertex
            || !seen_edges.insert(edge.associative_id)
            || !seen_starts.insert(edge.start_vertex)
        {
            return false;
        }
    }
    true
}

fn parse_single_ref_property(source: View<'_>, version: u8, name: &str) -> Option<PmDcReference> {
    let mut cursor = Cursor::new(source);
    content_header(&mut cursor, version).ok()?;
    let refs = reference_list(&mut cursor, 2, name).ok()?;
    let [only] = refs.references() else {
        return None;
    };
    cursor.finish(name).ok()?;
    Some(*only)
}

fn parse_condition_group(source: View<'_>, version: u8) -> Option<PmDcReference> {
    let mut cursor = Cursor::new(source);
    content_header(&mut cursor, version).ok()?;
    let refs = reference_list(&mut cursor, 2, "boundary patch condition group").ok()?;
    let [only] = refs.references() else {
        return None;
    };
    let _trailing = cursor.reference("boundary patch condition link").ok()?;
    cursor.finish("boundary patch condition group").ok()?;
    Some(*only)
}

fn parse_loop(source: View<'_>, version: u8) -> Option<Vec<PmDcReference>> {
    let mut cursor = Cursor::new(source);
    content_header(&mut cursor, version).ok()?;
    if cursor.u32_array::<2>("boundary patch loop flags").ok()? != [0, 0] {
        return None;
    }
    let refs = reference_list(&mut cursor, 2, "boundary patch loop").ok()?;
    cursor.finish("boundary patch loop").ok()?;
    Some(refs.references().to_vec())
}

fn parse_edge_holder(source: View<'_>, version: u8) -> Option<PmDcReference> {
    let mut cursor = Cursor::new(source);
    content_header(&mut cursor, version).ok()?;
    let selection = cursor.reference("boundary patch edge selection").ok()?;
    cursor.finish("boundary patch edge holder").ok()?;
    Some(selection)
}

fn parse_selector_holder(
    source: View<'_>,
    version: u8,
) -> Option<(PmDcReference, PmDcReference, PmDcReference)> {
    let mut cursor = Cursor::new(source);
    state_content_header(&mut cursor, version).ok()?;
    if cursor.i32("boundary patch selector stamp").ok()? < -1 {
        return None;
    }
    let selectors = reference_list(&mut cursor, 2, "boundary patch selector list").ok()?;
    let [wrapper] = selectors.references() else {
        return None;
    };
    let list_b = reference_list(&mut cursor, 2, "boundary patch aux list b").ok()?;
    let list_c = reference_list(&mut cursor, 2, "boundary patch aux list c").ok()?;
    if !list_b.references().is_empty() || !list_c.references().is_empty() {
        return None;
    }
    if cursor.u32("boundary patch selector flag").ok()? != 1
        || cursor.u32("boundary patch selector reserved").ok()? != 0
    {
        return None;
    }
    let sketch = cursor.reference("boundary patch sketch reference").ok()?;
    let selection = cursor
        .reference("boundary patch selection back-reference")
        .ok()?;
    cursor.finish("boundary patch selector holder").ok()?;
    Some((*wrapper, sketch, selection))
}

fn parse_selector_wrapper(source: View<'_>, version: u8) -> Option<PmDcReference> {
    let mut cursor = Cursor::new(source);
    let _header_value = cursor.u32("selector wrapper header value").ok()?;
    let _header_id = cursor.u16("selector wrapper header id").ok()?;
    let _next = cursor.reference("selector wrapper next").ok()?;
    let _flags = cursor.u32("selector wrapper flags").ok()?;
    flags_extension(&mut cursor, version).ok()?;
    let refs = reference_list(&mut cursor, 2, "selector wrapper list").ok()?;
    let [only] = refs.references() else {
        return None;
    };
    if cursor.u32("selector wrapper zero").ok()? != 0 {
        return None;
    }
    let _context = cursor.u32("selector wrapper context").ok()?;
    cursor.finish("selector wrapper").ok()?;
    Some(*only)
}

fn parse_edge_selector(source: View<'_>, version: u8) -> Option<(LoopEdge, PmDcReference)> {
    let mut cursor = Cursor::new(source);
    let _header_value = cursor.u32("edge selector header value").ok()?;
    let _header_id = cursor.u16("edge selector header id").ok()?;
    let _next = cursor.reference("edge selector next").ok()?;
    let _flags = cursor.u32("edge selector flags").ok()?;
    flags_extension(&mut cursor, version).ok()?;
    if cursor.u32("edge selector reserved").ok()? != 0 {
        return None;
    }
    let associative_id = cursor.u32("edge selector associative id").ok()?;
    let entity_type = cursor.u32("edge selector entity type").ok()?;
    if entity_type != CURVE_ENTITY_TYPE {
        return None;
    }
    if cursor.u32("edge selector start flag 0").ok()? != 0 {
        return None;
    }
    let start_vertex = cursor.u32("edge selector start vertex").ok()?;
    if cursor.u32("edge selector start flag 1").ok()? != 1
        || cursor.u32("edge selector end flag 0").ok()? != 0
    {
        return None;
    }
    let end_vertex = cursor.u32("edge selector end vertex").ok()?;
    if cursor.u32("edge selector end flag 1").ok()? != 1
        || cursor.u8("edge selector tail flag").ok()? != 1
    {
        return None;
    }
    let sketch = cursor.reference("edge selector sketch").ok()?;
    cursor.finish("edge selector").ok()?;
    Some((
        LoopEdge {
            associative_id,
            start_vertex,
            end_vertex,
        },
        sketch,
    ))
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    loops: &HashMap<(String, u32), EdgeLoop>,
) -> Option<Result<FeatureResult, CodecError>> {
    if has_profile_form(source) {
        let profile = BoundaryProfile::new(source, label, PROFILE_SLOT, index, false)?;
        let result = super::body_result(ctx, source, RESULT_SLOT, index)?;
        if result.is_ok() {
            index.note_operation(
                &source.id(),
                Operation::Patch {
                    bounds: PatchRead::Profile(profile.resolve(index)),
                },
            );
        }
        return Some(result);
    }
    if !has_loop_form(source) {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let slots = source.properties.references();
    let loop_ordinal = slots[LOOP_SLOT].record_ordinal()?;
    let edge_loop = loops.get(&(token.to_owned(), loop_ordinal))?;
    let param = index.parameter(token, slots[ZERO_PARAM_SLOT].record_ordinal()?)?;
    if param.nominal_value.get() != 0.0 || param.model_value.get() != 0.0 {
        return None;
    }
    let [participant] = label.participants.references() else {
        return None;
    };
    if participant.record_ordinal() != Some(edge_loop.sketch_ordinal) {
        return None;
    }
    let sketch = index
        .sketches
        .get(&(token, edge_loop.sketch_ordinal))
        .and_then(Option::as_ref)?;
    let sketch_id = index.sketch_ids.get(sketch.id().as_str())?;
    let read_sketch = index.sketches_by_id.get(sketch_id.as_str())?;
    let mut curves = Vec::with_capacity(edge_loop.edges.len());
    let mut seen_ids = HashSet::with_capacity(edge_loop.edges.len());
    for edge in &edge_loop.edges {
        let entity_id = index.profiles.curve_entity_id(
            token,
            edge_loop.sketch_ordinal,
            read_sketch,
            i64::from(edge.associative_id),
        )?;
        if !seen_ids.insert(entity_id.clone()) {
            return None;
        }
        curves.push(entity_id);
    }
    let result = super::body_result(ctx, source, RESULT_SLOT, index)?;
    if result.is_ok() {
        index.note_operation(
            &source.id(),
            Operation::Patch {
                bounds: PatchRead::Loop(curves),
            },
        );
    }
    Some(result)
}

pub(crate) fn native_losses(
    nodes: super::node::Nodes<'_>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let count = nodes.native().filter(|(_, family)| *family == KIND).count();
    crate::loss::InventorLossCode::FeatureBoundaryPatchOperandsNative.counted(count, |count| format!(
            "Retained {count} Boundary Patch feature(s) natively: their boundary is not a profile selection of one sketch, and its loop and segment records are not read."
        ))
}

#[cfg(test)]
mod tests;
