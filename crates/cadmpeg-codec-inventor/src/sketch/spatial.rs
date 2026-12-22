// SPDX-License-Identifier: Apache-2.0
//! Spatial sketches: the sketch record, its arc, spline, route-line,
//! ellipse-arc, and copied-curve members, its plain-relation members, and the
//! model-space bounds. Points and lines are read with the work geometry,
//! which shares their record types.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use cadmpeg_core::{
    decode::{DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::hash::digest::Sha256Digest;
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

/// A spatial spline: a stored polynomial curve block with three-coordinate
/// poles.
pub(crate) const SPLINE_TYPE: [u8; 16] = [
    0xde, 0xab, 0x44, 0x7c, 0xd2, 0x11, 0x7a, 0x25, 0x60, 0x00, 0x8c, 0xb7, 0xb0, 0x35, 0xc3, 0xb0,
];

/// A route line: a spatial line that also lists the point at its middle.
pub(crate) const ROUTE_TYPE: [u8; 16] = [
    0x98, 0x5d, 0xa4, 0xc1, 0x37, 0x47, 0x88, 0x03, 0xbf, 0x8d, 0xee, 0x8b, 0x5f, 0x1a, 0x5d, 0xc9,
];

/// A spatial ellipse arc: an ellipse carrier with the angle interval of the
/// piece.
pub(crate) const ELLIPSE_ARC_TYPE: [u8; 16] = [
    0x6b, 0x71, 0x43, 0x9e, 0xd2, 0x11, 0xa5, 0x0f, 0x60, 0x00, 0x84, 0xb7, 0xb0, 0x35, 0xc3, 0xb0,
];

/// A copied curve: a reference curve that stores no geometry of its own.
pub(crate) const COPIED_CURVE_TYPE: [u8; 16] = [
    0x43, 0xad, 0x86, 0x0b, 0x1c, 0x42, 0x69, 0x4a, 0xe0, 0xe0, 0xde, 0xaa, 0xb1, 0x6e, 0x71, 0x54,
];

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

/// The stored curve block of a spatial spline: the polynomial lane of the
/// planar member curve with three-coordinate poles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SplineCurve {
    pub(crate) form: u32,
    pub(crate) degree: u32,
    pub(crate) tolerance: FiniteReal,
    pub(crate) knot_value: u32,
    pub(crate) knots: Vec<FiniteReal>,
    pub(crate) weight_value: u32,
    pub(crate) weights: Vec<FiniteReal>,
    pub(crate) pole_value: u32,
    pub(crate) poles: Vec<[FiniteReal; 3]>,
    pub(crate) pole_tolerance: FiniteReal,
    pub(crate) values: [u32; 2],
    pub(crate) interval: [FiniteReal; 2],
}

/// A spatial spline member. The bytes after the primary curve block are
/// retained; their roles are not resolved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SplinePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    pub(crate) values: Vec<u32>,
    /// The listed points; the first two are the curve's end points.
    pub(crate) points: PmDcReferenceList,
    pub(crate) state: u32,
    pub(crate) curve: SplineCurve,
    pub(crate) terminal_value: FiniteReal,
    /// The retained bytes after the primary curve block.
    pub(crate) tail_len: u64,
    pub(crate) tail_sha256: String,
}

impl RecordPayload for SplinePayload {
    const KIND: &'static str = "spatial-sketch-spline";
}

/// A route line member: the work-axis grammar with the point at the middle
/// also listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct RoutePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    pub(crate) values: Vec<u32>,
    /// The two end points and the point at the middle.
    pub(crate) points: PmDcReferenceList,
    pub(crate) marker: bool,
    pub(crate) origin: [FiniteReal; 3],
    pub(crate) span: [FiniteReal; 3],
    pub(crate) state: u8,
}

impl RecordPayload for RoutePayload {
    const KIND: &'static str = "spatial-sketch-route";
}

/// A spatial ellipse arc member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct EllipseArcPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    pub(crate) values: Vec<u32>,
    /// The two end points.
    pub(crate) points: PmDcReferenceList,
    pub(crate) center: [FiniteReal; 3],
    /// The unit direction of the major axis.
    pub(crate) major_direction: [FiniteReal; 3],
    /// The unit direction of the minor axis, square to the major direction.
    pub(crate) minor_direction: [FiniteReal; 3],
    /// The semiaxis along the major direction.
    pub(crate) major_radius: FiniteReal,
    /// The semiaxis along the minor direction.
    pub(crate) minor_radius: FiniteReal,
    /// The start and end angles in radians.
    pub(crate) start: FiniteReal,
    pub(crate) end: FiniteReal,
}

impl RecordPayload for EllipseArcPayload {
    const KIND: &'static str = "spatial-sketch-ellipse-arc";
}

/// A copied curve member. The record stores no geometry: the owning sketch,
/// the listed end points, and a value whose role is not resolved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CopiedCurvePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    pub(crate) values: Vec<u32>,
    /// The listed end points.
    pub(crate) points: PmDcReferenceList,
    pub(crate) value: u32,
    /// The retained bytes after the value.
    pub(crate) tail_len: u64,
    pub(crate) tail_sha256: String,
}

impl RecordPayload for CopiedCurvePayload {
    const KIND: &'static str = "spatial-sketch-copied-curve";
}

/// The fields a spatial curve member shares for the native-link check: the
/// content header, the listed points, the value words, and the save version.
pub(crate) trait SpatialCurveMember {
    /// The content header of the record.
    fn header(&self) -> &PmDcContentHeader;
    /// The listed points.
    fn points(&self) -> &PmDcReferenceList;
    /// The u32 values after `entity_flags`; the second is the packed
    /// reference to the spatial sketch that lists the record.
    fn values(&self) -> &[u32];
    /// The segment major version the record was saved with.
    fn save_version_major(&self) -> u8;
}

macro_rules! spatial_curve_member {
    ($payload:ident) => {
        impl SpatialCurveMember for $payload {
            fn header(&self) -> &PmDcContentHeader {
                &self.header
            }
            fn points(&self) -> &PmDcReferenceList {
                &self.points
            }
            fn values(&self) -> &[u32] {
                &self.values
            }
            fn save_version_major(&self) -> u8 {
                self.save_version_major
            }
        }
    };
}

spatial_curve_member!(SplinePayload);
spatial_curve_member!(RoutePayload);
spatial_curve_member!(EllipseArcPayload);
spatial_curve_member!(CopiedCurvePayload);

pub(crate) type LocatedArc = Located<ArcPayload>;

pub(crate) type LocatedConstraint = Located<ConstraintPayload>;

pub(crate) type LocatedSpline = Located<SplinePayload>;

pub(crate) type LocatedRoute = Located<RoutePayload>;

pub(crate) type LocatedEllipseArc = Located<EllipseArcPayload>;

pub(crate) type LocatedCopiedCurve = Located<CopiedCurvePayload>;

#[derive(Default)]
pub(crate) struct Inventory {
    pub(crate) records: Vec<Record>,
    pub(crate) arcs: Vec<LocatedArc>,
    pub(crate) constraints: Vec<LocatedConstraint>,
    pub(crate) splines: Vec<LocatedSpline>,
    pub(crate) routes: Vec<LocatedRoute>,
    pub(crate) ellipse_arcs: Vec<LocatedEllipseArc>,
    pub(crate) copied_curves: Vec<LocatedCopiedCurve>,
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
        // The members a spatial sketch lists: arcs, splines, route lines, ellipse
        // arcs, copied curves, and plain relations are read here; points and
        // lines are read with the work geometry.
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
                    SPLINE_TYPE => parse_spline(ctx, member.payload, version).and_then(|payload| {
                        push_record(
                            ctx,
                            &mut inventory.splines,
                            payload,
                            SPLINE_TYPE,
                            token,
                            ordinal,
                            "admit Inventor spatial sketch spline",
                        )
                    }),
                    ROUTE_TYPE => parse_route(member.payload, version).and_then(|payload| {
                        push_record(
                            ctx,
                            &mut inventory.routes,
                            payload,
                            ROUTE_TYPE,
                            token,
                            ordinal,
                            "admit Inventor spatial sketch route line",
                        )
                    }),
                    ELLIPSE_ARC_TYPE => {
                        parse_ellipse_arc(member.payload, version).and_then(|payload| {
                            push_record(
                                ctx,
                                &mut inventory.ellipse_arcs,
                                payload,
                                ELLIPSE_ARC_TYPE,
                                token,
                                ordinal,
                                "admit Inventor spatial sketch ellipse arc",
                            )
                        })
                    }
                    COPIED_CURVE_TYPE => {
                        parse_copied_curve(member.payload, version).and_then(|payload| {
                            push_record(
                                ctx,
                                &mut inventory.copied_curves,
                                payload,
                                COPIED_CURVE_TYPE,
                                token,
                                ordinal,
                                "admit Inventor spatial sketch copied curve",
                            )
                        })
                    }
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

/// Width in bytes of every scalar of a stored curve lane.
const SCALAR_WIDTH: u32 = 8;

fn width(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    if cursor.u32("spatial curve scalar width")? != SCALAR_WIDTH {
        return Err(CodecError::NotImplemented(
            "Inventor spatial curve scalar width is not 8".into(),
        ));
    }
    Ok(())
}

fn reals(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    count: u32,
    field: &'static str,
) -> Result<Vec<FiniteReal>, CodecError> {
    let count = cursor.view().counted(u64::from(count), 8).ok_or_else(|| {
        CodecError::malformed("Inventor spatial curve scalar count exceeds remaining payload")
    })?;
    let mut values = ctx.alloc_filled_bounded(count, FiniteReal::ZERO, field)?;
    for value in &mut values {
        *value = cursor.f64(field)?;
    }
    Ok(values)
}

/// The retained bytes after a parsed prefix, as their length and digest.
fn retained_tail(cursor: Cursor<'_>) -> (u64, String) {
    let view = cursor.into_view();
    (
        cadmpeg_core::decode::u64_from_index(view.remaining()),
        String::from(Sha256Digest::digest(view.unread())),
    )
}

/// The stored curve block of a spatial spline.
fn spline_curve(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
) -> Result<SplineCurve, CodecError> {
    let form = cursor.u32("spatial spline curve form")?;
    let degree = cursor.u32("spatial spline degree")?;
    let tolerance = cursor.f64("spatial spline tolerance")?;
    let knot_count = cursor.u32("spatial spline knot count")?;
    let knot_value = cursor.u32("spatial spline knot value")?;
    width(cursor)?;
    let knots = reals(
        ctx,
        cursor,
        knot_count,
        "read Inventor spatial spline knots",
    )?;
    let weight_count = cursor.u32("spatial spline weight count")?;
    let weight_value = cursor.u32("spatial spline weight value")?;
    width(cursor)?;
    let weights = reals(
        ctx,
        cursor,
        weight_count,
        "read Inventor spatial spline weights",
    )?;
    let pole_count = cursor.u32("spatial spline pole count")?;
    let pole_value = cursor.u32("spatial spline pole value")?;
    width(cursor)?;
    let scalar_count = pole_count
        .checked_mul(3)
        .ok_or_else(|| CodecError::malformed("Inventor spatial spline pole count overflows"))?;
    let poles = reals(
        ctx,
        cursor,
        scalar_count,
        "read Inventor spatial spline poles",
    )?
    .chunks_exact(3)
    .map(|pole| [pole[0], pole[1], pole[2]])
    .collect();
    let pole_tolerance = cursor.f64("spatial spline pole tolerance")?;
    let values = cursor.u32_array("spatial spline curve values")?;
    let interval = [
        cursor.f64("spatial spline interval")?,
        cursor.f64("spatial spline interval")?,
    ];
    Ok(SplineCurve {
        form,
        degree,
        tolerance,
        knot_value,
        knots,
        weight_value,
        weights,
        pole_value,
        poles,
        pole_tolerance,
        values,
        interval,
    })
}

fn parse_spline(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<SplinePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spatial spline entity flags")?;
    let values = entity_values(&mut cursor, version)?;
    let points = reference_list_with_context(ctx, &mut cursor, 2, "spatial spline point list")?;
    let state = cursor.u32("spatial spline state")?;
    let curve = spline_curve(ctx, &mut cursor)?;
    let terminal_value = cursor.f64("spatial spline terminal value")?;
    let (tail_len, tail_sha256) = retained_tail(cursor);
    Ok(SplinePayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        points,
        state,
        curve,
        terminal_value,
        tail_len,
        tail_sha256,
    })
}

fn parse_route(source: View<'_>, version: u8) -> Result<RoutePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spatial route entity flags")?;
    let values = entity_values(&mut cursor, version)?;
    let points = reference_list(&mut cursor, 2, "spatial route point list")?;
    let marker =
        cursor.peek_u32("spatial route frame marker")? == crate::feature::WORK_PLANE_FRAME_MARKER;
    if marker {
        cursor.u32("spatial route frame marker")?;
    }
    let origin = f64_triple(&mut cursor, "spatial route origin")?;
    let span = f64_triple(&mut cursor, "spatial route span")?;
    let state = cursor.u8("spatial route state")?;
    cursor.finish("spatial route")?;
    Ok(RoutePayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        points,
        marker,
        origin,
        span,
        state,
    })
}

fn parse_ellipse_arc(source: View<'_>, version: u8) -> Result<EllipseArcPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spatial ellipse arc entity flags")?;
    let values = entity_values(&mut cursor, version)?;
    let points = reference_list(&mut cursor, 2, "spatial ellipse arc point list")?;
    let center = f64_triple(&mut cursor, "spatial ellipse arc center")?;
    let major_direction = f64_triple(&mut cursor, "spatial ellipse arc major direction")?;
    let minor_direction = f64_triple(&mut cursor, "spatial ellipse arc minor direction")?;
    let major_radius = cursor.f64("spatial ellipse arc major radius")?;
    let minor_radius = cursor.f64("spatial ellipse arc minor radius")?;
    let start = cursor.f64("spatial ellipse arc start angle")?;
    let end = cursor.f64("spatial ellipse arc end angle")?;
    cursor.finish("spatial ellipse arc")?;
    Ok(EllipseArcPayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        points,
        center,
        major_direction,
        minor_direction,
        major_radius,
        minor_radius,
        start,
        end,
    })
}

fn parse_copied_curve(source: View<'_>, version: u8) -> Result<CopiedCurvePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spatial copied curve entity flags")?;
    let values = entity_values(&mut cursor, version)?;
    let points = reference_list(&mut cursor, 2, "spatial copied curve point list")?;
    let value = cursor.u32("spatial copied curve value")?;
    let (tail_len, tail_sha256) = retained_tail(cursor);
    Ok(CopiedCurvePayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        points,
        value,
        tail_len,
        tail_sha256,
    })
}

#[cfg(test)]
mod tests;
