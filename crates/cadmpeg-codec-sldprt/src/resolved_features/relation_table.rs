// SPDX-License-Identifier: Apache-2.0
//! Per-sketch relation tables.
//!
//! A sketch block in a feature-input lane is a chain of counted ARRAYS of
//! marker records: points, lines, arcs, then other curves. The array's `u32`
//! count sits 14 bytes before its first record, and ten bytes precede every
//! record: a `u16` external flag, the `u32` contour ordinal and a `u32` id.
//! External-reference records (flag 1) hold slots like local ones.
//!
//! After the block comes its RELATION TABLE. Each row is:
//!
//! | bytes | field |
//! |---|---|
//! | `u32` | native relation code (`SketchRelationKind::from_native_code`) |
//! | `02 00` | constant |
//! | `u16` | row flag, 0 or 1 |
//! | `00 00 fe ff 00 00` | constant |
//! | 12 bytes each | operand handle cells |
//!
//! A handle cell is a class tag (or an inline class declaration), the `u16`
//! slot in the operand kind's array, `ff ff ff ff` and four zero bytes. A
//! local point record lists the curves that end at it in the same cells, which
//! is how the line and arc tags are learned without reading a relation code.
//!
//! The code is the native relation taxonomy of
//! `SketchRelationKind::from_native_code`. A flag-0 row's solved geometry
//! satisfies its relation. A flag-1 row is a relation that the sketch does not
//! apply (open item DI-45): it is never typed, and the design leaves it out.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::stored::NATIVE_TO_IR;
use crate::word::{CLASS_TAG_BIT, LONG_TAG_WORD};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::declaration::schema_one_declarations;
use crate::design_read::relations::{
    class_tag_property, native_operand, ArrayKind, RecordDimension, RecordOperand, RecordOrigin,
    RecordRelation, RowDimension, RowGroup, RowPlace, RowRelation, RowRelations, SketchConstraint,
    SketchConstraintDefinitionInput, SketchCoordinateAxis, SketchSameCoordinate, UnownedRow,
};
use crate::design_read::sketches::{ListRecord, SketchEntity, SketchGeometryDefinition};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::nonblank_literal;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::sketch_measure::{Residual, Tolerance};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;

use super::assembly::is_supplemental_config_lane;
use super::markers::{sketch_marker_offsets, sketch_marker_prefix_at};
use super::measure;
use super::sketch_lists::{external_pointer, point_record};
use super::sketch_projection::is_profile_stream_sketch;
use super::transforms::sketch_entity_locus_points;
use crate::carchive::reader::{
    WalkedDimension, WalkedEntry, WalkedGroup, WalkedOffset, WalkedRecordKind, WalkedRow,
    WalkedSketch,
};
use crate::records::{FeatureInputLane, SketchInputEntity};

const ROW_HEADER_TAIL: [u8; 10] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xfe, 0xff, 0x00, 0x00];
const ARC_TAIL: [u8; 16] = [
    0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff,
];
// resource-cap: MAX_ARRAY = 2
const MAX_ARRAY: usize = 100_000;
// resource-cap: MAX_OPERANDS = 1
const MAX_OPERANDS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum HandleTag {
    /// `0x8000 | class index`.
    Class(u16),
    /// `ff 7f` and a `u32` class index.
    Wide(u32),
    Declared(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowOperand {
    pub(crate) tag: HandleTag,
    pub(crate) slot: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelationRow {
    pub(crate) offset: usize,
    pub(crate) code: u32,
    pub(crate) flag: u16,
    pub(crate) operands: Vec<RowOperand>,
    /// The name of the offset dimension that sizes the relation.
    pub(crate) size: Option<String>,
}

impl RelationRow {
    fn walked(payload: &[u8], row: &WalkedRow, offsets: &[WalkedOffset]) -> Option<Self> {
        let (mut operands, _) = handle_cells(payload, row.cells);
        if operands.len() != row.operands.len() {
            let named = row.operands.iter().map(|(class, slot)| {
                let tag = HandleTag::Declared(class.clone());
                Some(RowOperand {
                    tag,
                    slot: (*slot)?,
                })
            });
            operands = named.collect::<Option<_>>()?;
        }
        // The class map of the lane holds no wide tag; the walk reads its class.
        for (operand, (class, _)) in operands.iter_mut().zip(&row.operands) {
            if matches!(operand.tag, HandleTag::Wide(_)) && class_kind(class).is_some() {
                operand.tag = HandleTag::Declared(class.clone());
            }
        }
        let code = View::u32_le_at(payload, row.at)?;
        let sizes = |offset: &&WalkedOffset| {
            if !offset.applied {
                return false;
            }
            let operand = offset.operand.map(usize::from);
            match code {
                OFFSET_EDGE => {
                    let position = row.place.map(|(_, position)| position);
                    !offset.sketch && operand.is_some() && operand == position
                }
                SKETCH_OFFSET => {
                    offset.sketch && operand.is_some() && operand == usize::try_from(row.index).ok()
                }
                _ => false,
            }
        };
        let size = offsets.iter().find(sizes);
        Some(Self {
            offset: row.at,
            code,
            flag: u16::from(!row.applied),
            operands,
            size: size.map(|offset| offset.name.clone()),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SketchTable {
    pub(crate) points: Vec<usize>,
    pub(crate) lines: Vec<usize>,
    pub(crate) arcs: Vec<usize>,
    /// The records of the other curves, which only the walk of the archive tells apart.
    pub(crate) ellipses: Vec<usize>,
    pub(crate) splines: Vec<usize>,
    pub(crate) parabolas: Vec<usize>,
    /// Texts, and faces that hold points of a spatial sketch.
    pub(crate) others: Vec<usize>,
    pub(crate) groups: Vec<WalkedGroup>,
    pub(crate) dimensions: Vec<WalkedDimension>,
    pub(crate) rows: Vec<RelationRow>,
}

impl SketchTable {
    pub(crate) fn record(&self, kind: ArrayKind, slot: u16) -> Option<usize> {
        let array = match kind {
            ArrayKind::Point => &self.points,
            ArrayKind::Line => &self.lines,
            ArrayKind::Arc => &self.arcs,
            ArrayKind::Ellipse => &self.ellipses,
            ArrayKind::Spline => &self.splines,
            ArrayKind::Parabola => &self.parabolas,
            ArrayKind::Plane | ArrayKind::Surface => &self.others,
        };
        array.get(usize::from(slot)).copied()
    }

    /// The arrays and the relations of the sketch that the walk of the archive read.
    fn walked(payload: &[u8], sketch: &WalkedSketch) -> Self {
        let mut table = Self::default();
        for &(at, kind) in &sketch.records {
            match kind {
                WalkedRecordKind::Point => table.points.push(at),
                WalkedRecordKind::Line => table.lines.push(at),
                WalkedRecordKind::Arc => table.arcs.push(at),
                WalkedRecordKind::Ellipse => table.ellipses.push(at),
                WalkedRecordKind::Spline => table.splines.push(at),
                WalkedRecordKind::Parabola => table.parabolas.push(at),
                WalkedRecordKind::Other => table.others.push(at),
            }
        }
        let members = sketch.groups.iter().flat_map(|group| &group.members);
        let rows = sketch.rows.iter().chain(members.map(|member| &member.row));
        table.groups.clone_from(&sketch.groups);
        table.dimensions.clone_from(&sketch.dimensions);
        table.rows = rows
            .filter_map(|row| RelationRow::walked(payload, row, &sketch.offsets))
            .collect();
        table
    }
}

/// The record arrays of a lane's sketches and the array that each handle tag
/// addresses in this lane, as its records and declarations state it.
#[derive(Debug, Default)]
pub(crate) struct LaneHandles {
    sketches: Vec<SketchTable>,
    /// The sketch and the array of each record.
    places: HashMap<usize, (usize, ArrayKind)>,
    kinds: HashMap<HandleTag, ArrayKind>,
}

impl LaneHandles {
    pub(crate) fn new(payload: &[u8]) -> Self {
        let sketches = lane_tables(payload);
        let kinds = tag_kinds_with_declarations([(payload, &sketches[..])], None);
        let mut places = HashMap::new();
        for (index, sketch) in sketches.iter().enumerate() {
            for (kind, records) in [
                (ArrayKind::Point, &sketch.points),
                (ArrayKind::Line, &sketch.lines),
                (ArrayKind::Arc, &sketch.arcs),
            ] {
                places.extend(records.iter().map(|&record| (record, (index, kind))));
            }
        }
        Self {
            sketches,
            places,
            kinds,
        }
    }

    pub(crate) fn kind(&self, tag: u16) -> Option<ArrayKind> {
        self.kinds.get(&HandleTag::Class(tag)).copied()
    }

    /// The records at `slot` in the arrays of `kind` that hold one of `records`,
    /// `None` where no such array holds one.
    pub(crate) fn beside(
        &self,
        records: impl IntoIterator<Item = usize>,
        kind: ArrayKind,
        slot: u16,
    ) -> Option<Vec<usize>> {
        let sketches = records
            .into_iter()
            .filter_map(|record| self.places.get(&record))
            .filter(|(_, array)| *array == kind)
            .map(|(sketch, _)| *sketch)
            .collect::<HashSet<_>>();
        (!sketches.is_empty()).then(|| {
            sketches
                .into_iter()
                .filter_map(|sketch| self.sketches.get(sketch)?.record(kind, slot))
                .collect()
        })
    }
}

pub(crate) fn row_id(lane_key: &str, offset: usize) -> String {
    format!("sldprt:model:sketch-constraint#relation-row:{lane_key}:{offset}")
}

fn marker_offsets(payload: &[u8]) -> Vec<usize> {
    sketch_marker_offsets(payload, 0..payload.len())
        .filter(|&at| marker_at(payload, at))
        .collect()
}

fn slice_at(payload: &[u8], base: usize, start: usize, end: usize) -> Option<&[u8]> {
    payload.get(base.checked_add(start)?..base.checked_add(end)?)
}

fn bump_count<K: Ord>(counts: &mut BTreeMap<K, usize>, key: K) {
    let count = counts.entry(key).or_insert(0_usize);
    if let Some(next) = count.checked_add(1) {
        *count = next;
    }
}

/// A marker record: one of the three prefixes, `ff ff ff ff ?? ?? ff ff` at
/// `+5`, and `f32` −1 at `+13`. The two middle bytes are `ff ff` in most
/// records and `04 00` in construction lines kept in a line array.
fn marker_at(payload: &[u8], offset: usize) -> bool {
    sketch_marker_prefix_at(payload, offset)
        && slice_at(payload, offset, 5, 9) == Some(&[0xff; 4])
        && slice_at(payload, offset, 11, 13) == Some(&[0xff; 2])
        && slice_at(payload, offset, 13, 17) == Some(&[0x00, 0x00, 0x80, 0xbf])
}

fn curve_body(payload: &[u8], offset: usize) -> bool {
    slice_at(payload, offset, 48, 56) == Some(&1.0f64.to_le_bytes())
        && slice_at(payload, offset, 72, 80) == Some(&(-1.0f64).to_le_bytes())
}

fn record_kind(payload: &[u8], offset: usize) -> Option<ArrayKind> {
    if curve_body(payload, offset) {
        if slice_at(payload, offset, 86, 102) == Some(&ARC_TAIL) {
            return Some(ArrayKind::Arc);
        }
        return (offset
            .checked_add(80)
            .and_then(|at| View::u16_le_at(payload, at))
            == Some(0))
        .then_some(ArrayKind::Line);
    }
    point_record(payload, offset).then_some(ArrayKind::Point)
}

fn external(payload: &[u8], offset: usize) -> bool {
    offset
        .checked_sub(10)
        .and_then(|at| View::u16_le_at(payload, at))
        == Some(1)
}

fn array_kind(payload: &[u8], records: &[usize]) -> Option<ArrayKind> {
    let mut kind = None;
    for &record in records {
        if external(payload, record) {
            continue;
        }
        let this = record_kind(payload, record)?;
        match kind {
            None => kind = Some(this),
            Some(seen) if seen != this => return None,
            Some(_) => {}
        }
    }
    kind
}

pub(crate) fn handle_cells(payload: &[u8], mut offset: usize) -> (Vec<RowOperand>, usize) {
    let mut cells = Vec::new();
    while cells.len() < MAX_OPERANDS {
        let Some(tag) = View::u16_le_at(payload, offset) else {
            break;
        };
        let (tag, slot_at) = match tag {
            0xffff => {
                let Some(declared) = crate::declaration::declaration_at(payload, offset) else {
                    break;
                };
                let Some(body) = declared.body() else {
                    break;
                };
                (HandleTag::Declared(declared.name.to_owned()), body)
            }
            LONG_TAG_WORD => {
                let Some(index_at) = offset.checked_add(2) else {
                    break;
                };
                let Some(index) = View::u32_le_at(payload, index_at) else {
                    break;
                };
                let Some(next) = offset.checked_add(6) else {
                    break;
                };
                (HandleTag::Wide(index), next)
            }
            tag if tag & CLASS_TAG_BIT != 0 => {
                let Some(next) = offset.checked_add(2) else {
                    break;
                };
                (HandleTag::Class(tag), next)
            }
            _ => break,
        };
        if slice_at(payload, slot_at, 2, 10)
            != Some(&[0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00])
        {
            break;
        }
        let Some(slot) = View::u16_le_at(payload, slot_at) else {
            break;
        };
        cells.push(RowOperand { tag, slot });
        let Some(next) = slot_at.checked_add(10) else {
            break;
        };
        offset = next;
    }
    (cells, offset)
}

fn rows_between(payload: &[u8], start: usize, end: usize) -> Vec<RelationRow> {
    let mut rows = Vec::new();
    let end = end.min(payload.len());
    let mut offset = start;
    while let Some(header_end) = offset.checked_add(14) {
        if header_end > end {
            break;
        }
        let header = slice_at(payload, offset, 4, 14);
        let candidate = header.is_some_and(|header| {
            header[..2] == ROW_HEADER_TAIL[..2]
                && matches!(header[2], 0 | 1)
                && header[3..] == ROW_HEADER_TAIL[3..]
        });
        if candidate {
            let code = View::u32_le_at(payload, offset).unwrap_or(0);
            let flag = offset
                .checked_add(6)
                .and_then(|at| View::u16_le_at(payload, at))
                .unwrap_or(0);
            if (1..=255).contains(&code) {
                let (operands, after) = handle_cells(payload, header_end);
                rows.push(RelationRow {
                    offset,
                    code,
                    flag,
                    operands,
                    size: None,
                });
                offset = after.max(header_end);
                continue;
            }
        }
        let Some(next) = offset.checked_add(1) else {
            break;
        };
        offset = next;
    }
    rows
}

pub(crate) fn lane_tables(payload: &[u8]) -> Vec<SketchTable> {
    let markers = marker_offsets(payload);
    let mut sketches: Vec<SketchTable> = Vec::new();
    let mut last_records: Vec<usize> = Vec::new();
    let mut index = 0;
    while index < markers.len() {
        let mut chained = false;
        let mut cursor = index;
        let mut in_sketch = false;
        while cursor < markers.len() {
            let Some(count) = markers[cursor]
                .checked_sub(14)
                .and_then(|at| View::u32_le_at(payload, at))
            else {
                break;
            };
            let Ok(count) = usize::try_from(count) else {
                break;
            };
            if count == 0 || count > MAX_ARRAY {
                break;
            }
            let Some(next_cursor) = cursor.checked_add(count) else {
                break;
            };
            if next_cursor > markers.len() {
                break;
            }
            let Some(last_record) = next_cursor.checked_sub(1) else {
                break;
            };
            let records = &markers[cursor..next_cursor];
            match array_kind(payload, records) {
                Some(ArrayKind::Point) => {
                    sketches.push(SketchTable {
                        points: records.to_vec(),
                        ..SketchTable::default()
                    });
                    last_records.push(last_record);
                    in_sketch = true;
                }
                kind => {
                    if let (true, Some(sketch), Some(last)) =
                        (in_sketch, sketches.last_mut(), last_records.last_mut())
                    {
                        let array = match kind {
                            Some(ArrayKind::Line) => Some(&mut sketch.lines),
                            Some(ArrayKind::Arc) => Some(&mut sketch.arcs),
                            _ => None,
                        };
                        if let Some(array) = array {
                            if array.is_empty() {
                                *array = records.to_vec();
                            }
                        }
                        *last = last_record;
                    }
                }
            }
            chained = true;
            cursor = next_cursor;
        }
        index = if chained {
            cursor
        } else {
            let Some(next_index) = index.checked_add(1) else {
                break;
            };
            next_index
        };
    }
    for (sketch, &last) in sketches.iter_mut().zip(&last_records) {
        let start = markers[last];
        let end = last
            .checked_add(1)
            .and_then(|next| markers.get(next).copied())
            .unwrap_or(payload.len());
        sketch.rows = rows_between(payload, start, end);
    }
    sketches
}

fn point_cells(payload: &[u8], record: usize) -> Vec<RowOperand> {
    for tag_at in [64_usize, 56] {
        if let Some(end_tag) = tag_at.checked_add(2) {
            if slice_at(payload, record, tag_at, end_tag) == Some(&[0x1e, 0]) {
                if let Some(cells_at) = record.checked_add(tag_at).and_then(|at| at.checked_add(22))
                {
                    return handle_cells(payload, cells_at).0;
                }
            }
        }
    }
    Vec::new()
}

fn curve_ends(payload: &[u8], record: usize) -> Option<[u16; 2]> {
    curve_body(payload, record).then_some([
        View::u16_le_at(payload, record.checked_add(64)?)?,
        View::u16_le_at(payload, record.checked_add(66)?)?,
    ])
}

const POINT_HANDLE: &str = "sgPointHandle";
const LINE_HANDLE: &str = "sgLineHandle";
const ARC_HANDLE: &str = "sgArcHandle";

fn tag_kinds_with_declarations<'a>(
    lanes: impl IntoIterator<Item = (&'a [u8], &'a [SketchTable])> + Clone,
    cached_declarations: Option<&[&[(usize, String)]]>,
) -> HashMap<HandleTag, ArrayKind> {
    let mut votes: HashMap<HandleTag, BTreeMap<u8, usize>> = HashMap::new();
    for (payload, sketches) in lanes.clone() {
        for sketch in sketches {
            let mut ends: HashMap<(ArrayKind, u16), [u16; 2]> = HashMap::new();
            for (kind, array) in [
                (ArrayKind::Line, &sketch.lines),
                (ArrayKind::Arc, &sketch.arcs),
            ] {
                for (slot, &record) in array.iter().enumerate() {
                    if let (Ok(slot), Some(pair)) =
                        (u16::try_from(slot), curve_ends(payload, record))
                    {
                        ends.insert((kind, slot), pair);
                    }
                }
            }
            for (position, &record) in sketch.points.iter().enumerate() {
                let Ok(position) = u16::try_from(position) else {
                    continue;
                };
                for cell in point_cells(payload, record) {
                    for (kind, key) in [(ArrayKind::Line, 1u8), (ArrayKind::Arc, 2u8)] {
                        if ends
                            .get(&(kind, cell.slot))
                            .is_some_and(|pair| pair.contains(&position))
                        {
                            bump_count(votes.entry(cell.tag.clone()).or_default(), key);
                        }
                    }
                }
            }
        }
    }
    let mut kinds = HashMap::new();
    for (tag, counts) in votes {
        let total: usize = counts.values().sum();
        if let Some((&key, &best)) = counts.iter().max_by_key(|(_, &count)| count) {
            if best >= 2
                && best
                    .checked_mul(10)
                    .zip(total.checked_mul(9))
                    .is_some_and(|(lhs, rhs)| lhs >= rhs)
            {
                kinds.insert(
                    tag,
                    if key == 1 {
                        ArrayKind::Line
                    } else {
                        ArrayKind::Arc
                    },
                );
            }
        }
    }
    let mut unknown = std::collections::BTreeSet::new();
    for (_, sketches) in lanes.clone() {
        for row in sketches.iter().flat_map(|sketch| &sketch.rows) {
            for operand in &row.operands {
                if let HandleTag::Class(tag) = operand.tag {
                    if !kinds.contains_key(&operand.tag) {
                        unknown.insert(tag);
                    }
                }
            }
        }
    }
    if unknown.is_empty() {
        return kinds;
    }
    let mut declared: Vec<(usize, usize, String)> = Vec::new();
    if let Some(cached) = cached_declarations {
        for (lane, entries) in cached.iter().enumerate() {
            for (at, name) in *entries {
                if !declared.iter().any(|(_, _, seen)| seen == name) {
                    declared.push((lane, *at, name.clone()));
                }
            }
        }
    } else {
        for (lane, (payload, _)) in lanes.into_iter().enumerate() {
            for (at, name) in handle_declarations(payload) {
                if !declared.iter().any(|(_, _, seen)| *seen == name) {
                    declared.push((lane, at, name));
                }
            }
        }
    }
    let lanes_declaring = declared
        .iter()
        .map(|(lane, _, _)| *lane)
        .collect::<HashSet<_>>();
    if declared.is_empty() || lanes_declaring.len() != 1 {
        if unknown.len() == 1 {
            if let Some(&tag) = unknown.iter().next() {
                kinds.insert(HandleTag::Class(tag), ArrayKind::Point);
            }
        }
        return kinds;
    }
    declared.sort_by_key(|(_, at, _)| *at);
    let order = declared
        .into_iter()
        .map(|(_, _, name)| name)
        .collect::<Vec<_>>();
    let mut anchors = kinds
        .iter()
        .filter_map(|(tag, kind)| match tag {
            HandleTag::Class(tag) => order
                .iter()
                .position(|name| class_kind(name) == Some(*kind))
                .map(|position| (*tag, position)),
            _ => None,
        })
        .collect::<Vec<_>>();
    anchors.sort_unstable();
    if anchors.windows(2).any(|pair| pair[0].1 >= pair[1].1) {
        return kinds;
    }
    let mut bounds = vec![(None, None)];
    bounds.extend(
        anchors
            .iter()
            .map(|&(tag, position)| (Some(tag), Some(position))),
    );
    bounds.push((None, None));
    for gap in bounds.windows(2) {
        let (low_tag, low_position) = gap[0];
        let (high_tag, high_position) = gap[1];
        let tags = unknown
            .iter()
            .copied()
            .filter(|&tag| {
                low_tag.is_none_or(|low| tag > low) && high_tag.is_none_or(|high| tag < high)
            })
            .collect::<Vec<_>>();
        let Some(first) = low_position.map_or(Some(0), |position| position.checked_add(1)) else {
            continue;
        };
        let last = high_position.unwrap_or(order.len());
        let classes = order.get(first..last).unwrap_or_default();
        if !tags.is_empty() && tags.len() == classes.len() {
            for (tag, class) in tags.into_iter().zip(classes) {
                if let Some(kind) = class_kind(class) {
                    kinds.insert(HandleTag::Class(tag), kind);
                }
            }
        }
    }
    kinds
}

pub(crate) fn operand_kind(
    operand: &RowOperand,
    kinds: &HashMap<HandleTag, ArrayKind>,
    classes: Option<&HashMap<u16, String>>,
) -> Option<ArrayKind> {
    let class = match &operand.tag {
        HandleTag::Declared(name) => Some(name),
        HandleTag::Class(tag) => classes.and_then(|classes| classes.get(&(tag & !CLASS_TAG_BIT))),
        HandleTag::Wide(_) => None,
    };
    match class {
        Some(class) => class_kind(class),
        None => kinds.get(&operand.tag).copied(),
    }
}

/// The record array of the handle class `class`.
pub(crate) fn class_kind(class: &str) -> Option<ArrayKind> {
    match class {
        POINT_HANDLE => Some(ArrayKind::Point),
        LINE_HANDLE => Some(ArrayKind::Line),
        ARC_HANDLE => Some(ArrayKind::Arc),
        "sgEllipseHandle" => Some(ArrayKind::Ellipse),
        "sgSplineHandle" => Some(ArrayKind::Spline),
        "sgParabolaHandle" => Some(ArrayKind::Parabola),
        "sg3DPlaneHandle" => Some(ArrayKind::Plane),
        "sg3DParametricSurfaceHandle" => Some(ArrayKind::Surface),
        _ => None,
    }
}

pub(crate) fn handle_declarations(payload: &[u8]) -> Vec<(usize, String)> {
    schema_one_declarations(payload)
        .filter(|declaration| {
            declaration.name.starts_with("sg") && declaration.name.ends_with("Handle")
        })
        .map(|declaration| (declaration.offset, declaration.name.to_owned()))
        .collect()
}

/// Native coordinates (metres) of a local point record with tag `1e 00`.
fn point_coordinates(payload: &[u8], record: usize) -> Option<[f64; 2]> {
    if curve_body(payload, record) {
        return None;
    }
    for tag_at in [64_usize, 56] {
        if let Some(end_tag) = tag_at.checked_add(2) {
            if slice_at(payload, record, tag_at, end_tag) == Some(&[0x1e, 0]) {
                let base = record.checked_add(tag_at)?;
                let u = View::f64_le_at(payload, base.checked_add(2)?)?;
                let v = View::f64_le_at(payload, base.checked_add(10)?)?;
                return (u.is_finite() && v.is_finite()).then_some([u, v]);
            }
        }
    }
    None
}

/// The curves of one sketch block by the point slots they name: end points at
/// `+64`, `+66` and an arc's centre at `+84`. Built once per block, so a
/// point operand is resolved without scanning every curve.
struct CurveIndex {
    by_slot: HashMap<u16, Vec<usize>>,
}

impl CurveIndex {
    fn new(payload: &[u8], sketch: &SketchTable) -> Self {
        let mut by_slot = HashMap::<u16, Vec<usize>>::new();
        for &curve in sketch.lines.iter().chain(&sketch.arcs) {
            let Some(ends) = curve_ends(payload, curve) else {
                continue;
            };
            let centre = (slice_at(payload, curve, 86, 102) == Some(&ARC_TAIL))
                .then(|| {
                    curve
                        .checked_add(84)
                        .and_then(|at| View::u16_le_at(payload, at))
                })
                .flatten();
            let mut slots = vec![ends[0], ends[1]];
            slots.extend(centre);
            slots.sort_unstable();
            slots.dedup();
            for slot in slots {
                by_slot.entry(slot).or_default().push(curve);
            }
        }
        Self { by_slot }
    }
}

/// The code and the operands of a row, each with the array and the slot of its record. The flag of a
/// row can differ in another configuration, and the design states that of the drawn one.
type RowKey = (u32, Vec<(Option<ArrayKind>, u16)>);

fn row_key(
    row: &RelationRow,
    kinds: &HashMap<HandleTag, ArrayKind>,
    classes: Option<&HashMap<u16, String>>,
) -> RowKey {
    let operands = row.operands.iter();
    let operands = operands.map(|operand| (operand_kind(operand, kinds, classes), operand.slot));
    (row.code, operands.collect())
}

/// The class, the name and the operands of a dimension.
type DimensionKey<'a> = (&'a str, &'a str, &'a [(String, Option<u16>)]);

fn dimension_key(dimension: &WalkedDimension) -> DimensionKey<'_> {
    (&dimension.class, &dimension.name, &dimension.operands)
}

/// The relation instances of `lane` that lie in the objects of the `dimensions` that `taken` holds
/// for, by id.
fn instances_within<'a>(
    lane: &'a FeatureInputLane,
    dimensions: &'a [WalkedDimension],
    taken: impl Fn(&WalkedDimension) -> bool + 'a,
) -> impl Iterator<Item = String> + 'a {
    let taken = dimensions.iter().filter(move |dimension| taken(dimension));
    taken.flat_map(|dimension| {
        let span = u64_from_index(dimension.at)..u64_from_index(dimension.end);
        let instances = lane.relation_instances.iter();
        let within = instances.filter(move |instance| span.contains(&instance.offset));
        within.map(|instance| instance.id.clone())
    })
}

/// The sketch entities of one lane by the record that states each.
struct RecordEntities<'a> {
    markers: HashMap<u64, &'a SketchInputEntity>,
    by_marker: &'a HashMap<&'a str, &'a SketchEntity>,
    by_list_record: HashMap<usize, &'a SketchEntity>,
}

impl<'a> RecordEntities<'a> {
    fn marker(&self, record: usize) -> Option<&'a SketchInputEntity> {
        self.markers.get(&u64::try_from(record).ok()?).copied()
    }

    fn entity(&self, record: usize) -> Option<&'a SketchEntity> {
        match self.marker(record) {
            Some(marker) => self.by_marker.get(marker.id()).copied(),
            None => None,
        }
        .or_else(|| self.by_list_record.get(&record).copied())
    }

    /// The sketch that an entity of the records of `sketch` is in.
    fn drawn(&self, sketch: &SketchTable) -> Option<&'a SketchId> {
        let curves = [
            &sketch.lines,
            &sketch.arcs,
            &sketch.ellipses,
            &sketch.splines,
        ];
        let mut records = curves.into_iter().flatten().chain(&sketch.points);
        let entity = records.find_map(|&record| self.entity(record))?;
        Some(&entity.sketch)
    }

    /// The sketch that shares the object `sketch`, where no marker of a feature stands for its
    /// records.
    fn shared(&self, sketch: &SketchTable) -> Option<&'a SketchId> {
        let mut counts = BTreeMap::<&SketchId, usize>::new();
        for record in sketch
            .points
            .iter()
            .chain(&sketch.lines)
            .chain(&sketch.arcs)
        {
            if let Some(entity) = self.by_list_record.get(record) {
                bump_count(&mut counts, &entity.sketch);
            }
        }
        most_named(&counts)
    }
}

fn point_locus_on_curves(
    payload: &[u8],
    sketch: &SketchTable,
    curves: &CurveIndex,
    slot: u16,
    records: &RecordEntities<'_>,
) -> Option<SketchLocus> {
    let record = sketch.record(ArrayKind::Point, slot)?;
    let [u, v] = point_coordinates(payload, record)?;
    let target = [u * NATIVE_TO_IR, v * NATIVE_TO_IR];
    let tolerance = RELATIVE_TOLERANCE * target[0].abs().max(target[1].abs()).max(1.0);
    for &curve in curves.by_slot.get(&slot)? {
        let Some(entity) = records.entity(curve) else {
            continue;
        };
        for (at, role) in sketch_entity_locus_points(entity).into_iter().flatten() {
            if (at.u - target[0]).abs() <= tolerance && (at.v - target[1]).abs() <= tolerance {
                return Some(SketchLocus::from((entity.id(), role)));
            }
        }
    }
    None
}

const RELATIVE_TOLERANCE: f64 = 1e-6;

const DIRECTION_TOLERANCE: f64 = 1e-7;

/// The codes of rows that the design states with operands outside the sketch, and those of its own
/// rows that [`typed_definition`] does not type.
const ROW_CODES: [u32; 23] = [
    4,
    5,
    6,
    7,
    8,
    9,
    10,
    11,
    12,
    13,
    14,
    OFFSET_EDGE,
    17,
    25,
    26,
    27,
    28,
    32,
    40,
    SKETCH_OFFSET,
    EQUAL_TANGENT,
    EQUAL_CURVATURE,
    INTERSECTION,
];
/// The codes of rows whose second curve is the offset of the first.
pub(crate) const OFFSET_EDGE: u32 = 16;
pub(crate) const SKETCH_OFFSET: u32 = 47;

/// The code of a tangency at the end that two curves share.
pub(crate) const EQUAL_TANGENT: u32 = 62;
/// The code of two curves with one tangent and one curvature at the end that they share.
pub(crate) const EQUAL_CURVATURE: u32 = 80;
/// The code between a curve that an intersection makes and a piece of it.
pub(crate) const INTERSECTION: u32 = 56;

const TYPED_CODES: [u32; 16] = [
    4,
    5,
    6,
    7,
    8,
    9,
    11,
    12,
    13,
    14,
    25,
    26,
    27,
    28,
    INTERSECTION,
    EQUAL_TANGENT,
];

struct Resolved<'a> {
    kind: Option<ArrayKind>,
    tag: HandleTag,
    slot: u16,
    record: Option<usize>,
    marker: Option<&'a SketchInputEntity>,
    entity: Option<SketchEntityId>,
    locus: Option<SketchLocus>,
}

impl Resolved<'_> {
    fn complete(&self, in_sketch: impl Fn(&SketchEntityId) -> bool) -> bool {
        match self.kind {
            None => false,
            Some(ArrayKind::Point) => self
                .locus
                .as_ref()
                .is_some_and(|locus| in_sketch(locus.entity())),
            Some(_) => self.entity.as_ref().is_some_and(in_sketch),
        }
    }
}

const COINCIDENT: u32 = 9;
const CONCENTRIC: u32 = 10;

/// The operands of a row of flag `0`, where each is a place of the sketch or an entity outside it,
/// and the design types no row of those operands yet.
fn row_relation(
    row: &RelationRow,
    operands: &[Resolved<'_>],
    in_sketch: impl Fn(&SketchEntityId) -> bool + Copy,
    projected: impl Fn(usize) -> Option<RowPlace>,
) -> Option<RowRelation> {
    if row.flag != 0 || !ROW_CODES.contains(&row.code) {
        return None;
    }
    let operands = operands.iter().map(|operand| {
        let kind = operand.kind?;
        let own = operand
            .locus
            .clone()
            .filter(|_| operand.complete(in_sketch));
        let place = own.map(RowPlace::Own);
        Some((kind, place.or_else(|| projected(operand.record?))?))
    });
    let mut operands = operands.collect::<Option<Vec<_>>>()?;
    let mut code = row.code;
    let points = operands
        .iter()
        .filter(|(kind, _)| *kind == ArrayKind::Point)
        .count();
    if code == CONCENTRIC && points == 1 {
        // A point concentric with a circle or an arc stands on its center.
        for (kind, place) in &mut operands {
            if *kind == ArrayKind::Arc {
                let RowPlace::Own(SketchLocus::Entity(curve)) = place else {
                    return None;
                };
                *place = RowPlace::Own(SketchLocus::Center(curve.clone()));
                *kind = ArrayKind::Point;
            }
        }
        code = COINCIDENT;
    }
    Some(RowRelation {
        code,
        operands,
        size: row.size.clone(),
    })
}

/// The records of `lane` that the handles `operands` select. `projected` gives what a record from
/// outside the sketch names.
fn record_operands(
    operands: &[Resolved<'_>],
    lane: &str,
    projected: impl Fn(usize) -> Option<RowPlace>,
) -> Option<Vec<RecordOperand>> {
    let operands = operands.iter().map(|operand| {
        let offset = operand.record?;
        let origin = match projected(offset) {
            Some(RowPlace::Outside(projection)) => RecordOrigin::Outside(projection),
            _ => RecordOrigin::Sketch,
        };
        Some(RecordOperand {
            kind: operand.kind?,
            tag: handle_tag_text(&operand.tag),
            slot: operand.slot,
            record: operand.marker.map(|marker| marker.id().to_owned()),
            list_record: ListRecord {
                lane: lane.to_owned(),
                offset,
            },
            origin,
        })
    });
    operands.collect()
}

fn geometry_kind(entity: &SketchEntity) -> Option<ArrayKind> {
    match entity.geometry.definition() {
        SketchGeometryDefinition::Point { .. } => Some(ArrayKind::Point),
        SketchGeometryDefinition::Line { .. } => Some(ArrayKind::Line),
        SketchGeometryDefinition::Arc { .. } | SketchGeometryDefinition::Circle { .. } => {
            Some(ArrayKind::Arc)
        }
        SketchGeometryDefinition::Ellipse { .. } => Some(ArrayKind::Ellipse),
        SketchGeometryDefinition::Nurbs { .. } => Some(ArrayKind::Spline),
        SketchGeometryDefinition::Native { .. } => None,
    }
}

fn typed_definition(
    code: u32,
    operands: &[Resolved<'_>],
) -> Option<SketchConstraintDefinitionInput> {
    use ArrayKind::{Arc, Ellipse, Line, Point, Spline};
    use SketchConstraintDefinitionInput as Def;
    if !TYPED_CODES.contains(&code) {
        return None;
    }
    let kinds = operands
        .iter()
        .map(|operand| operand.kind)
        .collect::<Option<Vec<_>>>()?;
    let entity = |index: usize| {
        operands
            .get(index)
            .and_then(|operand| operand.entity.clone())
    };
    let locus = |index: usize| {
        operands
            .get(index)
            .and_then(|operand| operand.locus.clone())
    };
    let pick = |kind: ArrayKind| kinds.iter().position(|&seen| seen == kind);
    let others = |kind: ArrayKind| {
        kinds
            .iter()
            .enumerate()
            .filter(|(_, &seen)| seen != kind)
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
    };
    let same_coordinate = |axis| {
        SketchSameCoordinate::try_new(locus(0)?, locus(1)?, axis)
            .ok()
            .map(|relation| Def::SameCoordinate { relation })
    };
    match (code, kinds.as_slice()) {
        (4, [Line]) => Some(Def::Horizontal { entity: entity(0)? }),
        (5, [Line]) => Some(Def::Vertical { entity: entity(0)? }),
        (4 | 25, [Point, Point]) => same_coordinate(SketchCoordinateAxis::V),
        (5 | 26, [Point, Point]) => same_coordinate(SketchCoordinateAxis::U),
        (6 | EQUAL_TANGENT, [Line | Arc, Arc] | [Arc, Line]) => Some(Def::Tangent {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (7, [Line, Line]) => Some(Def::Parallel {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (8, [Line, Line]) => Some(Def::Perpendicular {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (27 | INTERSECTION, [Line, Line]) => Some(Def::Collinear {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (14, [Line, Line] | [Arc, Arc]) => Some(Def::Equal {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (28 | INTERSECTION, [Arc, Arc]) => Some(Def::Coradial {
            first: entity(0)?,
            second: entity(1)?,
        }),
        (9, [Point, Point]) => Some(Def::CoincidentLoci {
            loci: vec![locus(0)?, locus(1)?],
        }),
        (9, [Point, Line | Arc] | [Line | Arc, Point]) => {
            let point = pick(Point)?;
            let curve = others(Point).first().copied()?;
            Some(Def::PointOnObject {
                point: locus(point)?,
                entity: entity(curve)?,
            })
        }
        (12, [Point, Line | Arc] | [Line | Arc, Point]) => Some(Def::Midpoint {
            point: locus(pick(Point)?)?,
            entity: entity(others(Point).first().copied()?)?,
        }),
        (13, _) if kinds.len() == 3 && kinds.iter().filter(|&&kind| kind == Point).count() == 1 => {
            let curves = others(Point);
            Some(Def::AtIntersection {
                point: locus(pick(Point)?)?,
                first: entity(*curves.first()?)?,
                second: entity(*curves.get(1)?)?,
            })
        }
        (11, [Point, Point, Line]) => Some(Def::Symmetric {
            first: locus(0)?,
            second: locus(1)?,
            axis: entity(2)?,
        }),
        (11, [Arc, Arc, Line] | [Ellipse, Ellipse, Line] | [Spline, Spline, Line]) => {
            Some(Def::Symmetric {
                first: SketchLocus::Entity(entity(0)?),
                second: SketchLocus::Entity(entity(1)?),
                axis: entity(2)?,
            })
        }
        _ => None,
    }
}

struct SolvedRow {
    reach: f64,
}

impl Tolerance for SolvedRow {
    fn length(&self, _: f64) -> f64 {
        RELATIVE_TOLERANCE * self.reach
    }

    fn angle(&self, _: f64) -> f64 {
        DIRECTION_TOLERANCE
    }
}

fn holds(
    definition: &SketchConstraintDefinitionInput,
    entities: &HashMap<&SketchEntityId, &SketchEntity>,
) -> bool {
    let (_, relation) = definition.stated();
    let entity = |id: &SketchEntityId| entities.get(id).copied();
    let reach = measure::reach(&relation, entity);
    if let Some(mirrored) = splines_mirror(definition, entity) {
        return mirrored;
    }
    measure::residual(&relation, None, entity, &SolvedRow { reach }).is_some_and(Residual::holds)
}

/// Whether the line of a symmetry of two splines maps each control point of one onto that of the
/// other, with the same knots. `None` for another relation.
fn splines_mirror<'a>(
    definition: &SketchConstraintDefinitionInput,
    entity: impl Fn(&SketchEntityId) -> Option<&'a SketchEntity>,
) -> Option<bool> {
    let SketchConstraintDefinitionInput::Symmetric {
        first: SketchLocus::Entity(first),
        second: SketchLocus::Entity(second),
        axis,
    } = definition
    else {
        return None;
    };
    let spline = |id: &SketchEntityId| match entity(id)?.geometry.definition() {
        SketchGeometryDefinition::Nurbs { curve } => Some(curve),
        _ => None,
    };
    let (first, second) = (spline(first)?, spline(second)?);
    let SketchGeometryDefinition::Line { start, end } = entity(axis)?.geometry.definition() else {
        return Some(false);
    };
    let along = Point2::new(end.u - start.u, end.v - start.v);
    let length = along.u.hypot(along.v);
    let image = |point: Point2| {
        let (u, v) = (point.u - start.u, point.v - start.v);
        let foot = 2.0 * (u * along.u + v * along.v) / length;
        Point2::new(
            start.u + foot * along.u / length - u,
            start.v + foot * along.v / length - v,
        )
    };
    let (
        PcurveNurbsPoles::Polynomial {
            points: first_poles,
        },
        PcurveNurbsPoles::Polynomial {
            points: second_poles,
        },
    ) = (first.pole_rows(), second.pole_rows())
    else {
        return Some(false);
    };
    let near = |(one, other): (&FinitePoint2, &FinitePoint2)| {
        let (one, other) = (image(one.get()), other.get());
        (one.u - other.u).hypot(one.v - other.v) <= EPS_MIRRORED_POLE_MM
    };
    let same = first.degree() == second.degree() && first_poles.len() == second_poles.len();
    let poles = first_poles.iter().zip(second_poles).all(near);
    let knots = first.knots().iter().zip(second.knots());
    let knots = knots
        .clone()
        .all(|(one, other)| (one - other).abs() <= RELATIVE_TOLERANCE);
    Some(length > 0.0 && same && poles && knots)
}

/// The largest distance between a control point and the image of the one it mirrors, in millimetres.
const EPS_MIRRORED_POLE_MM: f64 = 1.0e-6;

fn resolution(definition: &SketchConstraintDefinitionInput) -> u8 {
    match definition {
        SketchConstraintDefinitionInput::Native { operands, .. } => u8::from(
            !operands
                .iter()
                .any(|operand| operand.native_kind.as_str().ends_with(":unresolved")),
        ),
        _ => 2,
    }
}

#[cfg(test)]
pub(super) fn project_relation_tables(
    constraints: &mut Vec<SketchConstraint>,
    sketches_by_feature: &HashMap<&str, &SketchId>,
    sketch_entities: &[SketchEntity],
    lanes: &[FeatureInputLane],
) {
    project_relation_tables_with_cache(
        super::lane_cache::CachedLaneContext::default(),
        constraints,
        sketches_by_feature,
        sketch_entities,
        lanes,
    );
}

pub(super) fn project_relation_tables_with_cache(
    context: super::lane_cache::CachedLaneContext<'_, '_>,
    constraints: &mut Vec<SketchConstraint>,
    sketches_by_feature: &HashMap<&str, &SketchId>,
    sketch_entities: &[SketchEntity],
    lanes: &[FeatureInputLane],
) -> RowRelations {
    let mut read = RowRelations::default();
    let cache = context.cache;
    let tables = lanes
        .iter()
        .map(|lane| {
            let walked = context
                .exact
                .and_then(|exact| exact.walked_sketches(&lane.id));
            if let Some(walked) = walked {
                let tables = walked.iter().filter(|sketch| !sketch.origin);
                let tables = tables.map(|sketch| SketchTable::walked(&lane.native_payload, sketch));
                std::borrow::Cow::Owned(tables.collect())
            } else if let Some(cached) = cache.and_then(|cache| cache.get(lane)) {
                std::borrow::Cow::Borrowed(cached.relation_tables())
            } else {
                std::borrow::Cow::Owned(lane_tables(&lane.native_payload))
            }
        })
        .collect::<Vec<_>>();
    for lane in lanes {
        let exact = context.exact;
        if exact.is_some_and(|exact| exact.walked_sketches(&lane.id).is_some()) {
            read.unowned.insert(lane.id.clone(), Vec::new());
        }
    }
    if tables.iter().all(|sketches| {
        let bare = |sketch: &SketchTable| sketch.rows.is_empty() && sketch.dimensions.is_empty();
        sketches.iter().all(bare)
    }) {
        return read;
    }
    let cached_declarations = cache.and_then(|cache| {
        lanes
            .iter()
            .map(|lane| {
                cache
                    .get(lane)
                    .map(super::lane_cache::CachedLane::handle_declarations)
            })
            .collect::<Option<Vec<_>>>()
    });
    let kinds = tag_kinds_with_declarations(
        lanes
            .iter()
            .zip(&tables)
            .map(|(lane, sketches)| (&lane.native_payload[..], sketches.as_ref())),
        cached_declarations.as_deref(),
    );
    let entities = sketch_entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<HashMap<_, _>>();
    let mut entity_by_ref = HashMap::<&str, &SketchEntity>::new();
    for entity in sketch_entities {
        if let Some(native_ref) = entity.native_ref.as_deref() {
            entity_by_ref.entry(native_ref).or_insert(entity);
        }
    }
    let mut existing = HashMap::<String, usize>::new();
    for (index, constraint) in constraints.iter().enumerate() {
        existing
            .entry(constraint.id.as_str().to_owned())
            .or_insert(index);
    }
    let lane_records = lanes.iter().map(|lane| {
        let lane_key = lane.key();
        RecordEntities {
            markers: lane
                .sketch_entities
                .iter()
                .map(|marker| (marker.offset(), marker))
                .collect(),
            by_marker: &entity_by_ref,
            by_list_record: sketch_entities
                .iter()
                .filter_map(|entity| {
                    let record = entity.list_record.as_ref()?;
                    (record.lane == lane_key).then_some((record.offset, entity))
                })
                .collect(),
        }
    });
    let lane_records = lane_records.collect::<Vec<_>>();
    let mut drawn_rows = HashMap::<&SketchId, HashSet<RowKey>>::new();
    let mut drawn_dimensions = HashMap::<&SketchId, HashSet<DimensionKey<'_>>>::new();
    for ((lane, sketches), records) in lanes.iter().zip(&tables).zip(&lane_records) {
        let classes = context.exact.and_then(|exact| exact.known_tags(&lane.id));
        for sketch in sketches.as_ref() {
            if let Some(drawn) = records.drawn(sketch) {
                let rows = sketch.rows.iter().map(|row| row_key(row, &kinds, classes));
                drawn_rows.entry(drawn).or_default().extend(rows);
                let stated = drawn_dimensions.entry(drawn).or_default();
                stated.extend(sketch.dimensions.iter().map(dimension_key));
            }
        }
    }
    for ((lane, sketches), records) in lanes.iter().zip(&tables).zip(&lane_records) {
        let lane_key = lane.key();
        let walked = context
            .exact
            .and_then(|exact| exact.walked_sketches(&lane.id));
        let mut unowned = Vec::new();
        let classes = context.exact.and_then(|exact| exact.known_tags(&lane.id));
        let mut lane_sketches = HashMap::<&str, BTreeMap<&SketchId, usize>>::new();
        for marker in &lane.sketch_entities {
            if let (Some(feature), Some(entity)) = (
                marker.feature_ref.as_deref(),
                entity_by_ref.get(marker.id()),
            ) {
                bump_count(lane_sketches.entry(feature).or_default(), &entity.sketch);
            }
        }
        for sketch in sketches.as_ref() {
            read.unapplied
                .extend(instances_within(lane, &sketch.dimensions, |one| {
                    !one.applied
                }));
            // The stream of another configuration repeats the object of a sketch, and the design
            // draws its records once.
            let repeats = records.drawn(sketch).is_none();
            let block_feature = block_feature(sketch, records);
            let repeated = block_feature.filter(|_| repeats);
            let repeated = repeated.and_then(|feature| sketches_by_feature.get(feature));
            let stated = repeated.and_then(|&sketch| Some((sketch, drawn_dimensions.get(sketch)?)));
            if let Some((drawn, stated)) = stated {
                let within = instances_within(lane, &sketch.dimensions, |dimension| {
                    stated.contains(&dimension_key(dimension))
                });
                let within = within.map(|instance| (instance, drawn.clone()));
                read.repeated_dimensions.extend(within);
            }
            let block_sketch = block_feature.and_then(|feature| {
                let bound = sketches_by_feature.get(feature).copied();
                let own = lane_sketches.get(feature);
                let own =
                    own.filter(|_| bound.is_none_or(|sketch| !is_profile_stream_sketch(sketch)));
                own.and_then(most_named).or(bound)
            });
            let shared = is_supplemental_config_lane(lane)
                .then(|| records.shared(sketch))
                .flatten();
            let block_sketch = shared.or(block_sketch);
            let records_of = [&sketch.points, &sketch.lines, &sketch.arcs];
            let block_sketch = block_sketch.filter(|bound| {
                let mut stated = records_of.into_iter().flatten();
                stated.any(|&record| {
                    let entity = records.entity(record);
                    entity.is_some_and(|entity| &entity.sketch == *bound)
                })
            });
            if let (Some(bound), Some(feature)) = (block_sketch, block_feature) {
                let feature = feature.to_owned();
                read.sketch_features.insert(bound.clone(), feature);
            }
            if let Some(bound) = block_sketch {
                for (kind, array) in [
                    (ArrayKind::Point, &sketch.points),
                    (ArrayKind::Line, &sketch.lines),
                    (ArrayKind::Arc, &sketch.arcs),
                    (ArrayKind::Ellipse, &sketch.ellipses),
                    (ArrayKind::Spline, &sketch.splines),
                    (ArrayKind::Parabola, &sketch.parabolas),
                ] {
                    for (slot, &record) in (0..=u16::MAX).zip(array) {
                        let entity = records.entity(record);
                        let entity = entity.filter(|entity| &entity.sketch == bound);
                        if let Some(entity) = entity {
                            let slot = (bound.clone(), kind, slot);
                            read.slots
                                .entry(slot)
                                .or_insert_with(|| entity.id().clone());
                        }
                    }
                }
            }
            let projected = |record: usize| {
                let at = external_pointer(&lane.native_payload, record)?;
                let exact = context.exact?;
                exact.known_tags(&lane.id)?;
                Some(RowPlace::Outside(exact.projection(&lane.id, at).cloned()))
            };
            if let Some(bound) = block_sketch {
                let center = |entry: &WalkedEntry| {
                    let slot = entry.form.center()?;
                    let own = read.slots.get(&(bound.clone(), ArrayKind::Point, slot));
                    let own = own.map(|entity| RowPlace::Own(SketchLocus::Entity(entity.clone())));
                    own.or_else(|| projected(*sketch.points.get(usize::from(slot))?))
                };
                let groups = sketch.groups.iter().map(|group| RowGroup {
                    sketch: bound.clone(),
                    lane: lane_key.to_owned(),
                    centers: group.entries.iter().map(center).collect(),
                    group: group.clone(),
                });
                let groups = groups.collect::<Vec<_>>();
                read.groups.extend(groups);
            }
            if sketch.rows.is_empty() && sketch.dimensions.is_empty() {
                continue;
            }
            let curves = CurveIndex::new(&lane.native_payload, sketch);
            // The planes and the curved faces of a spatial sketch stand in one array, and no field
            // of a record that is read tells one from the other.
            let handles = sketch.rows.iter().flat_map(|row| &row.operands);
            let faces = handles.filter_map(|operand| operand_kind(operand, &kinds, classes));
            let faces = faces.filter(|kind| matches!(kind, ArrayKind::Plane | ArrayKind::Surface));
            let mixed = faces.collect::<HashSet<_>>().len() > 1;
            let resolve = |operand: &RowOperand| {
                let kind = operand_kind(operand, &kinds, classes);
                let kind = kind.filter(|kind| {
                    !mixed || !matches!(kind, ArrayKind::Plane | ArrayKind::Surface)
                });
                let record = kind.and_then(|kind| sketch.record(kind, operand.slot));
                let marker = record.and_then(|record| records.marker(record));
                let entity = record
                    .and_then(|record| records.entity(record))
                    .filter(|entity| kind.is_some() && geometry_kind(entity) == kind)
                    .map(|entity| entity.id().clone());
                let locus = match kind {
                    Some(ArrayKind::Point) => point_locus_on_curves(
                        &lane.native_payload,
                        sketch,
                        &curves,
                        operand.slot,
                        records,
                    )
                    .or_else(|| entity.clone().map(SketchLocus::Entity)),
                    Some(_) => entity.clone().map(SketchLocus::Entity),
                    None => None,
                };
                Resolved {
                    kind,
                    tag: operand.tag.clone(),
                    slot: operand.slot,
                    record,
                    marker,
                    entity,
                    locus,
                }
            };
            if let Some(bound) = block_sketch {
                let in_sketch = |entity: &SketchEntityId| {
                    let owner = entities.get(entity);
                    owner.is_some_and(|owner| &owner.sketch == bound)
                };
                let applied = sketch.dimensions.iter();
                let applied = applied.filter(|dimension| dimension.applied);
                let dimensions = applied.filter_map(|dimension| {
                    let handles = dimension.operands.iter();
                    let handles = handles.filter(|(class, _)| class_kind(class).is_some());
                    let operands = handles.map(|(class, slot)| {
                        let operand = resolve(&RowOperand {
                            tag: HandleTag::Declared(class.clone()),
                            slot: (*slot)?,
                        });
                        let own = operand.locus.clone();
                        let own = own.filter(|_| operand.complete(in_sketch));
                        let place = own.map(RowPlace::Own);
                        Some((operand.kind?, place.or_else(|| projected(operand.record?))?))
                    });
                    Some(RowDimension {
                        id: SketchConstraintId::mint(row_id(lane_key, dimension.at)).ok()?,
                        sketch: bound.clone(),
                        class: dimension.class.clone(),
                        name: dimension.name.clone(),
                        measure: dimension.measure,
                        operands: operands.collect(),
                    })
                });
                let dimensions = dimensions.collect::<Vec<_>>();
                read.dimensions.extend(dimensions);
            } else {
                let applied = sketch.dimensions.iter();
                let applied = applied.filter(|dimension| dimension.applied);
                let dimensions = applied.filter_map(|dimension| {
                    let handles = dimension.operands.iter();
                    let handles = handles.filter(|(class, _)| class_kind(class).is_some());
                    let operands = handles.map(|(class, slot)| {
                        Some(resolve(&RowOperand {
                            tag: HandleTag::Declared(class.clone()),
                            slot: (*slot)?,
                        }))
                    });
                    let operands = operands.collect::<Option<Vec<_>>>()?;
                    Some(RecordDimension {
                        lane: lane_key.to_owned(),
                        span: dimension.at..dimension.end,
                        class: dimension.class.clone(),
                        operands: record_operands(&operands, lane_key, projected)?,
                    })
                });
                read.unowned_dimensions.extend(dimensions);
            }
            for row in &sketch.rows {
                let row_identity = row_id(lane_key, row.offset);
                let earlier = existing.get(&row_identity).copied();
                if earlier
                    .is_some_and(|index| resolution(constraints[index].definition.kind()) == 2)
                {
                    continue;
                }
                let resolved = row.operands.iter().map(resolve).collect::<Vec<_>>();
                let owners = resolved.iter().filter_map(|operand| operand.marker);
                let owners = owners.filter_map(|marker| marker.feature_ref.as_deref());
                let owners = owners.collect::<HashSet<_>>();
                let block_owner = UnownedRow {
                    id: row_identity.clone(),
                    feature: block_feature.map(str::to_owned),
                    applied: row.flag == 0,
                    stated: (row.flag == 0)
                        .then(|| record_operands(&resolved, lane_key, projected))
                        .flatten()
                        .map(|operands| RecordRelation {
                            code: row.code,
                            flag: row.flag,
                            operands,
                        }),
                };
                let owner = match owners.into_iter().collect::<Vec<_>>()[..] {
                    [feature] => Some(feature),
                    [] => block_feature,
                    _ => None,
                };
                let owned = owner.and_then(|feature| {
                    let bound = sketches_by_feature.get(feature).copied();
                    let lane_sketch = lane_sketches
                        .get(feature)
                        .filter(|_| bound.is_none_or(|sketch| !is_profile_stream_sketch(sketch)))
                        .and_then(most_named);
                    lane_sketch.or(bound)
                });
                let Some(sketch_id) = shared.or(owned) else {
                    unowned.push(block_owner);
                    continue;
                };
                let repeated = drawn_rows.get(sketch_id).filter(|_| repeats);
                if repeated.is_some_and(|rows| rows.contains(&row_key(row, &kinds, classes))) {
                    read.repeated_rows.insert(row_identity);
                    continue;
                }
                let in_sketch = |entity: &SketchEntityId| {
                    entities
                        .get(entity)
                        .is_some_and(|owner| &owner.sketch == sketch_id)
                };
                let complete = resolved.iter().all(|operand| operand.complete(in_sketch));
                let typed = (row.flag == 0 && complete)
                    .then(|| typed_definition(row.code, &resolved))
                    .flatten()
                    .filter(|definition| holds(definition, &entities));
                let definition = match typed {
                    Some(definition) => definition,
                    None => native_definition(row, &resolved, in_sketch),
                };
                let rank = resolution(&definition);
                let relation = if rank < 2 {
                    row_relation(row, &resolved, in_sketch, projected)
                } else {
                    None
                };
                let Ok(definition) =
                    crate::design_read::relations::SketchConstraintDefinition::try_from(definition)
                else {
                    continue;
                };
                let Ok(id) = SketchConstraintId::mint(row_identity.clone()) else {
                    continue;
                };
                let projected = SketchConstraint {
                    id,
                    sketch: sketch_id.clone(),
                    definition,
                    driving: None,
                    native_ref: None,
                };
                let stated = relation.is_some();
                if let Some(relation) = relation {
                    read.rows.insert(projected.id.clone(), relation);
                }
                match earlier {
                    Some(index) => {
                        let known = resolution(constraints[index].definition.kind());
                        if stated || rank > known {
                            constraints[index] = projected;
                        }
                    }
                    None => {
                        existing.insert(row_identity, constraints.len());
                        constraints.push(projected);
                    }
                }
            }
        }
        if walked.is_some() {
            read.unowned.insert(lane.id.clone(), unowned);
        }
    }
    read
}

fn block_feature<'a>(sketch: &SketchTable, records: &RecordEntities<'a>) -> Option<&'a str> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for &record in sketch
        .points
        .iter()
        .chain(&sketch.lines)
        .chain(&sketch.arcs)
    {
        let feature = records
            .marker(record)
            .and_then(|marker| marker.feature_ref.as_deref());
        if let Some(feature) = feature {
            bump_count(&mut counts, feature);
        }
    }
    most_named(&counts)
}

/// The one key with the greatest count.
fn most_named<K: Copy>(counts: &BTreeMap<K, usize>) -> Option<K> {
    let most = counts.values().max()?;
    crate::sole::sole(counts.iter().filter(|(_, count)| *count == most)).map(|(key, _)| *key)
}

fn handle_tag_text(tag: &HandleTag) -> String {
    match tag {
        HandleTag::Class(tag) => format!("{tag:#06x}"),
        HandleTag::Wide(index) => format!("wide:{index}"),
        HandleTag::Declared(name) => name.clone(),
    }
}

fn native_definition(
    row: &RelationRow,
    operands: &[Resolved<'_>],
    in_sketch: impl Fn(&SketchEntityId) -> bool + Copy,
) -> SketchConstraintDefinitionInput {
    let mut entities = operands
        .iter()
        .filter_map(|operand| operand.entity.clone())
        .filter(|entity| in_sketch(entity))
        .collect::<Vec<_>>();
    entities.sort();
    entities.dedup();
    let mut properties = BTreeMap::new();
    let native_operands = operands
        .iter()
        .enumerate()
        .map(|(position, operand)| {
            properties.insert(class_tag_property(position), handle_tag_text(&operand.tag));
            let resolved = operand.record.is_some() && operand.complete(in_sketch);
            let record = operand.marker.map(|marker| marker.id().to_owned());
            native_operand(operand.kind, operand.slot, record, resolved)
        })
        .collect::<Vec<_>>();
    SketchConstraintDefinitionInput::Native {
        native_kind: nonblank_literal!("sldprt:sketch-relation:{}", row.code),
        native_flags: Some(u64::from(row.flag)),
        native_properties: properties,
        entities,
        parameter: None,
        operands: native_operands,
    }
}

#[cfg(test)]
mod tests;
