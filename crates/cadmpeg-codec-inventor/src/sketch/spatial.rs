// SPDX-License-Identifier: Apache-2.0
//! Spatial sketches: the sketch record, its arc and plain-relation members,
//! and the model-space bounds. Points and lines are read with the work
//! geometry, which shares their record types.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use cadmpeg_core::{
    decode::{DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use crate::{
    pmdc::{
        content_header, reference_list, reference_list_with_context, state_content_header, Cursor,
        PmDcContentHeader, PmDcReference, PmDcReferenceList,
    },
    record_identity::{push_record, Located, RecordPayload, RecordTypeId},
    record_issue::{RecordIssue, RecordIssueFamily},
    rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentKind},
};

pub(crate) const TYPE: [u8; 16] = [
    0xda, 0xd8, 0xe9, 0x3a, 0xd4, 0x11, 0x3a, 0x2c, 0xc0, 0x00, 0xad, 0x96, 0x7a, 0x14, 0x68, 0x4f,
];

/// A spatial arc or circle: the annotation edge-item type read as a curve
/// where a spatial sketch lists the record.
pub(crate) const ARC_TYPE: [u8; 16] = [
    0x6a, 0x71, 0x43, 0x9e, 0xd2, 0x11, 0xa5, 0x0f, 0x60, 0x00, 0x84, 0xb7, 0xb0, 0x35, 0xc3, 0xb0,
];

/// A spatial point-on-curve relation: a point and a curve it lies on.
pub(crate) const POINT_ON_CURVE_TYPE: [u8; 16] = [
    0x31, 0x89, 0x53, 0xc5, 0xd6, 0x11, 0x98, 0x0b, 0x45, 0x44, 0x2d, 0xa8, 0x00, 0x42, 0x54, 0x53,
];

/// A spatial fixed relation: one entity locked in place.
pub(crate) const FIXED_TYPE: [u8; 16] = [
    0x1c, 0x0e, 0x24, 0x4f, 0xd9, 0x45, 0xb8, 0xfa, 0xb2, 0x3a, 0xd5, 0xaf, 0x63, 0xdb, 0x21, 0xa5,
];

/// The work-point type, read as a spatial point where a spatial sketch lists
/// the record.
pub(crate) const POINT_TYPE: [u8; 16] = crate::feature::WORK_POINT_TYPE;

/// The work-axis type, read as a spatial line where a spatial sketch lists
/// the record.
pub(crate) const LINE_TYPE: [u8; 16] = crate::feature::WORK_AXIS_TYPE;

pub(crate) type Record = Located<Payload>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Payload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) state: i32,
    pub(crate) count_value: u32,
    pub(crate) entities: PmDcReferenceList,
    pub(crate) values: [u32; 2],
    pub(crate) lower: [FiniteReal; 3],
    pub(crate) upper: [FiniteReal; 3],
}

impl RecordPayload for Payload {
    const KIND: &'static str = "spatial-sketch";
}

/// A spatial arc or circle, in model-space internal centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ArcPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    pub(crate) values: Vec<u32>,
    /// The two end points, in order.
    pub(crate) points: PmDcReferenceList,
    pub(crate) center: [FiniteReal; 3],
    /// The unit normal the arc runs counter-clockwise about.
    pub(crate) normal: [FiniteReal; 3],
    /// The unit direction of angle 0, square to the normal.
    pub(crate) direction: [FiniteReal; 3],
    pub(crate) radius: FiniteReal,
    /// The start and end angles in radians.
    pub(crate) start: FiniteReal,
    pub(crate) end: FiniteReal,
    /// The centre point entity, where the record names one.
    pub(crate) center_point: PmDcReference,
}

impl RecordPayload for ArcPayload {
    const KIND: &'static str = "spatial-sketch-arc";
}

/// The plain relation kinds a spatial sketch lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ConstraintKind {
    PointOnCurve,
    Fixed,
}

/// A spatial sketch relation with the plain envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ConstraintPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) kind: ConstraintKind,
    pub(crate) state: i32,
    pub(crate) middle: PmDcReference,
    /// The relation's entities: a point and a curve for a point-on-curve
    /// relation, one entity for a fixed relation.
    pub(crate) entities: PmDcReferenceList,
    pub(crate) tag: u8,
    /// The packed reference to the spatial sketch that lists the record.
    pub(crate) sketch: PmDcReference,
    pub(crate) lists: [PmDcReferenceList; 2],
    /// The trailing word a point-on-curve record stores from segment major
    /// version 21.
    pub(crate) tail: Option<u32>,
}

impl RecordPayload for ConstraintPayload {
    const KIND: &'static str = "spatial-sketch-constraint";
}

pub(crate) type LocatedArc = Located<ArcPayload>;

pub(crate) type LocatedConstraint = Located<ConstraintPayload>;

#[derive(Default)]
pub(crate) struct Inventory {
    pub(crate) records: Vec<Record>,
    pub(crate) arcs: Vec<LocatedArc>,
    pub(crate) constraints: Vec<LocatedConstraint>,
    /// Member records a spatial sketch lists whose kind is not read, or
    /// whose record did not parse exactly, by type identifier.
    pub(crate) unread_members: BTreeMap<String, usize>,
    pub(crate) issues: Vec<RecordIssue>,
}

pub(crate) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<Inventory, CodecError> {
    let mut inventory = Inventory::default();
    for segment in &document.segments {
        if segment.kind != SegmentKind::PmDc {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        if !matches!(version, 15..=31) {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        let token = segment.pair.token.key();
        let by_ordinal = table
            .records
            .iter()
            .map(|record| (record.ordinal, record))
            .collect::<HashMap<_, _>>();
        let mut admitted = HashSet::new();
        for record in table.records.iter().filter(|record| record.type_id == TYPE) {
            match parse(ctx, record.payload, version) {
                Ok(payload) => {
                    push_record(
                        ctx,
                        &mut inventory.records,
                        payload,
                        TYPE,
                        token,
                        record.ordinal,
                        "admit Inventor spatial sketch record",
                    )?;
                    admitted.insert(record.ordinal);
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    ctx.charge_entities(1, "admit Inventor spatial sketch issue")?;
                    inventory.issues.push(RecordIssue {
                        family: RecordIssueFamily::Sketch {
                            type_id: RecordTypeId::from_bytes(TYPE),
                        },
                        segment_token: token.clone(),
                        record_ordinal: record.ordinal,
                        detail: crate::issue_detail(error)?,
                    });
                }
            }
        }
        // The members a spatial sketch lists: arcs and plain relations are
        // read here; points and lines are read with the work geometry.
        let mut seen = HashSet::new();
        for sketch in inventory.records.iter().filter(|record| {
            record.identity.segment_token.as_str() == token.as_str()
                && admitted.contains(&record.identity.record_ordinal)
        }) {
            for reference in sketch.entities.references() {
                let Some(ordinal) = reference.record_ordinal() else {
                    continue;
                };
                if !seen.insert(ordinal) {
                    continue;
                }
                let Some(member) = by_ordinal.get(&ordinal) else {
                    continue;
                };
                if member.type_id == POINT_TYPE || member.type_id == LINE_TYPE {
                    continue;
                }
                let result = match member.type_id {
                    ARC_TYPE => parse_arc(member.payload, version).and_then(|payload| {
                        push_record(
                            ctx,
                            &mut inventory.arcs,
                            payload,
                            ARC_TYPE,
                            token,
                            ordinal,
                            "admit Inventor spatial sketch arc",
                        )
                    }),
                    POINT_ON_CURVE_TYPE | FIXED_TYPE => {
                        let kind = if member.type_id == POINT_ON_CURVE_TYPE {
                            ConstraintKind::PointOnCurve
                        } else {
                            ConstraintKind::Fixed
                        };
                        parse_constraint(member.payload, version, kind).and_then(|payload| {
                            push_record(
                                ctx,
                                &mut inventory.constraints,
                                payload,
                                member.type_id,
                                token,
                                ordinal,
                                "admit Inventor spatial sketch constraint",
                            )
                        })
                    }
                    _ => {
                        *inventory
                            .unread_members
                            .entry(crate::pmdc::type_id_string(member.type_id))
                            .or_default() += 1;
                        continue;
                    }
                };
                match result {
                    Ok(()) => {}
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(_) => {
                        *inventory
                            .unread_members
                            .entry(crate::pmdc::type_id_string(member.type_id))
                            .or_default() += 1;
                    }
                }
            }
        }
    }
    Ok(inventory)
}

fn parse(ctx: &DecodeContext<'_>, source: View<'_>, version: u8) -> Result<Payload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32("spatial sketch state")?.cast_signed();
    let count_value = cursor.u32("spatial sketch count value")?;
    let entities = reference_list_with_context(ctx, &mut cursor, 8, "spatial sketch entities")?;
    let values = cursor.u32_array("spatial sketch values")?;
    let lower = f64_triple(&mut cursor, "spatial sketch lower")?;
    let upper = f64_triple(&mut cursor, "spatial sketch upper")?;
    cursor.finish("spatial sketch")?;
    Ok(Payload {
        save_version_major: version,
        header,
        state,
        count_value,
        entities,
        values,
        lower,
        upper,
    })
}

fn f64_triple(cursor: &mut Cursor<'_>, field: &'static str) -> Result<[FiniteReal; 3], CodecError> {
    Ok([cursor.f64(field)?, cursor.f64(field)?, cursor.f64(field)?])
}

/// The u32 values after `entity_flags`: two, and a third from segment major
/// version 22.
fn entity_values(cursor: &mut Cursor<'_>, version: u8) -> Result<Vec<u32>, CodecError> {
    let mut values = vec![
        cursor.u32("spatial entity value")?,
        cursor.u32("spatial entity value")?,
    ];
    if version > 21 {
        values.push(cursor.u32("spatial entity value")?);
    }
    Ok(values)
}

fn parse_arc(source: View<'_>, version: u8) -> Result<ArcPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spatial arc entity flags")?;
    let values = entity_values(&mut cursor, version)?;
    let points = reference_list(&mut cursor, 2, "spatial arc points")?;
    let center = f64_triple(&mut cursor, "spatial arc center")?;
    let normal = f64_triple(&mut cursor, "spatial arc normal")?;
    let direction = f64_triple(&mut cursor, "spatial arc direction")?;
    let radius = cursor.f64("spatial arc radius")?;
    let start = cursor.f64("spatial arc start angle")?;
    let end = cursor.f64("spatial arc end angle")?;
    let center_point = cursor.reference("spatial arc center point")?;
    cursor.finish("spatial arc")?;
    Ok(ArcPayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        points,
        center,
        normal,
        direction,
        radius,
        start,
        end,
        center_point,
    })
}

/// The plain relation envelope. The trailing word is read first; where that
/// read does not consume the record exactly, the read without it is tried.
/// The two reads differ in length, so at most one consumes the record.
fn parse_constraint(
    source: View<'_>,
    version: u8,
    kind: ConstraintKind,
) -> Result<ConstraintPayload, CodecError> {
    match parse_constraint_body(source, version, kind, true) {
        Ok(payload) => Ok(payload),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => parse_constraint_body(source, version, kind, false),
    }
}

fn parse_constraint_body(
    source: View<'_>,
    version: u8,
    kind: ConstraintKind,
    tail: bool,
) -> Result<ConstraintPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32("spatial constraint state")?.cast_signed();
    let middle = cursor.reference("spatial constraint middle reference")?;
    let entities = reference_list(&mut cursor, 2, "spatial constraint entities")?;
    let tag = cursor.u8("spatial constraint tag")?;
    let sketch = cursor.reference("spatial constraint sketch")?;
    let lists = [
        reference_list(&mut cursor, 6, "spatial constraint list")?,
        reference_list(&mut cursor, 6, "spatial constraint list")?,
    ];
    let tail = tail
        .then(|| cursor.u32("spatial constraint tail"))
        .transpose()?;
    cursor.finish("spatial constraint")?;
    Ok(ConstraintPayload {
        save_version_major: version,
        header,
        kind,
        state,
        middle,
        entities,
        tag,
        sketch,
        lists,
        tail,
    })
}

#[cfg(test)]
mod tests;
