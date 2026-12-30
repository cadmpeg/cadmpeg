// SPDX-License-Identifier: Apache-2.0
//! Typed planar-sketch records and closed neutral sketch graphs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::unique_index;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::regions::chains::{bounds_area, loops};
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform2;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize};

use crate::compact_matrix::{CompactMatrix, TRANSFORM_PREFIX};
use crate::pmdc::{
    content_header, inventor_id, reference_list, state_content_header, PmDcContentHeader,
    PmDcReference, PmDcReferenceList,
};
use crate::reader::Cursor;
use crate::record_identity::{
    push_identity, push_record, record_id, record_index, records_by_id, Located, RecordPayload,
};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RseInventory, SegmentKind};
use crate::units::MM_PER_CM;

pub(crate) mod block;
pub(crate) mod box_member;
pub(crate) mod circle_parameter;
pub(crate) mod curve;
pub(crate) mod group_member;
pub(crate) mod point_tail;
pub(crate) mod polygon;
pub(crate) mod projection;
pub(crate) mod read;
pub(crate) mod spatial;
pub(crate) mod text;

use point_tail::PointPairedAssociation;

const EPS_SKETCH_LINE_CARRIER_MATCHES_E10: f64 = 1.0e-10;
const EPS_SKETCH_LINE_ON_CARRIER_CM: f64 = 1.0e-6;
const EPS_SKETCH_PROJECT_PLACEMENT_E10: f64 = crate::units::EPS_FRAME_TIGHT;
const EPS_SKETCH_ARC_END_ON_CIRCLE_CM: f64 = 1.0e-6;
const EPS_SKETCH_ELLIPSE_END_ON_CURVE: f64 = 1.0e-6;
const MIDPOINT_VALUE_VERSION: u8 = 20;
/// Entity-flag bits that every planar curve form carries on curves of profile
/// wire bodies: `0x40`, `0x1000`, and `0x40000`.
const PROFILE_CURVE_FLAGS: u32 = 0x40 | 0x1000 | 0x4_0000;
const LINE_CIRCLE_PROFILE_FLAG: u32 = 0x200;
const REGION_CURVE_FLAG: u32 = 0x100;
const AXIS_LINE_FLAG: u32 = 0x8000;
const SPLINE_PROFILE_FLAG: u32 = 0x4;
const CURVE_CONSTRUCTION_FLAG: u32 = 0x8_0000;
const LINE_CONSTRUCTION_FLAGS: u32 = CURVE_CONSTRUCTION_FLAG | 0x20_0000;
const LINE_CIRCLE_CONSTRUCTION_FLAG: u32 = 0x800;
const USED_REGION_FLAG: u32 = 0x800_0000;

fn resolved_curve_flags(entity: &PmDcSketchEntity) -> u32 {
    match entity.kind {
        PmDcSketchEntityKind::Line { .. } => {
            PROFILE_CURVE_FLAGS
                | REGION_CURVE_FLAG
                | LINE_CIRCLE_PROFILE_FLAG
                | AXIS_LINE_FLAG
                | LINE_CONSTRUCTION_FLAGS
                | LINE_CIRCLE_CONSTRUCTION_FLAG
                | USED_REGION_FLAG
        }
        PmDcSketchEntityKind::Circle { .. } => {
            PROFILE_CURVE_FLAGS
                | REGION_CURVE_FLAG
                | CURVE_CONSTRUCTION_FLAG
                | LINE_CIRCLE_PROFILE_FLAG
                | LINE_CIRCLE_CONSTRUCTION_FLAG
                | USED_REGION_FLAG
        }
        PmDcSketchEntityKind::Ellipse { .. } | PmDcSketchEntityKind::MemberCurve { .. } => {
            PROFILE_CURVE_FLAGS | CURVE_CONSTRUCTION_FLAG | REGION_CURVE_FLAG
        }
        PmDcSketchEntityKind::Spline { .. } => {
            PROFILE_CURVE_FLAGS | CURVE_CONSTRUCTION_FLAG | SPLINE_PROFILE_FLAG
        }
        _ => PROFILE_CURVE_FLAGS | CURVE_CONSTRUCTION_FLAG,
    }
}

pub(crate) fn marks_construction(entity: &PmDcSketchEntity) -> bool {
    let flags = match entity.kind {
        PmDcSketchEntityKind::Line { .. } => {
            LINE_CONSTRUCTION_FLAGS | LINE_CIRCLE_CONSTRUCTION_FLAG
        }
        PmDcSketchEntityKind::Circle { .. } => {
            CURVE_CONSTRUCTION_FLAG | LINE_CIRCLE_CONSTRUCTION_FLAG
        }
        PmDcSketchEntityKind::Ellipse { .. }
        | PmDcSketchEntityKind::Spline { .. }
        | PmDcSketchEntityKind::MemberCurve { .. } => CURVE_CONSTRUCTION_FLAG,
        _ => 0,
    };
    entity.entity_flags & flags != 0
}

pub(crate) fn construction_carrier_conflict(
    entity: &PmDcSketchEntity,
    point: impl Fn(&str, u32) -> Option<[FiniteReal; 2]>,
) -> bool {
    let PmDcSketchEntityKind::Line {
        points,
        origin,
        direction,
        ..
    } = &entity.kind
    else {
        return false;
    };
    if !marks_construction(entity) {
        return false;
    }
    let [start, end, ..] = points.references() else {
        return false;
    };
    let token = entity.identity.segment_token.as_str();
    let (Some(start), Some(end)) = (point(token, start.index()), point(token, end.index())) else {
        return false;
    };
    let [start, end] = [start, end].map(|point| point.map(FiniteReal::get));
    let direction = direction.map(FiniteReal::get);
    if same_position(start, end) || direction == [0.0, 0.0] {
        return false;
    }
    !line_carrier_matches(origin.map(FiniteReal::get), direction, start, end)
}

const SAME_POSITION_ULPS: f64 = 4.0;

fn same_position(first: [f64; 2], second: [f64; 2]) -> bool {
    first
        .iter()
        .zip(&second)
        .all(|(a, b)| (a - b).abs() <= SAME_POSITION_ULPS * f64::EPSILON * a.abs().max(b.abs()))
}

pub(crate) fn degenerate_line(
    entity: &PmDcSketchEntity,
    point: impl Fn(&str, u32) -> Option<[FiniteReal; 2]>,
) -> bool {
    line_endpoints(entity, point).is_some_and(|(start, end)| same_position(start, end))
}

pub(crate) fn rounded_degenerate_line(
    entity: &PmDcSketchEntity,
    point: impl Fn(&str, u32) -> Option<[FiniteReal; 2]>,
) -> bool {
    line_endpoints(entity, point)
        .is_some_and(|(start, end)| start != end && same_position(start, end))
}

fn line_endpoints(
    entity: &PmDcSketchEntity,
    point: impl Fn(&str, u32) -> Option<[FiniteReal; 2]>,
) -> Option<([f64; 2], [f64; 2])> {
    let PmDcSketchEntityKind::Line { points, .. } = &entity.kind else {
        return None;
    };
    let [start, end, ..] = points.references() else {
        return None;
    };
    let token = entity.identity.segment_token.as_str();
    let start = point(token, start.index())?;
    let end = point(token, end.index())?;
    Some((start.map(FiniteReal::get), end.map(FiniteReal::get)))
}

/// `None` for a point, and for a curve that has a flag bit without a stated
/// meaning and no bit that marks construction geometry.
fn stated_construction(entity: &PmDcSketchEntity) -> Option<bool> {
    let marked = marks_construction(entity);
    let read = match entity.kind {
        PmDcSketchEntityKind::Point { .. } => false,
        _ => marked || entity.entity_flags & !resolved_curve_flags(entity) == 0,
    };
    read.then_some(marked)
}

const EPS_SKETCH_BLOCK_PLACEMENT_RIGID: f64 = 1.0e-9;
const CIRCLE_STATE_ARC: u8 = 0;
const CIRCLE_STATE_FULL: u8 = 1;

pub(crate) mod member_curve;
pub(crate) mod pattern;
pub(crate) mod spline;
pub(crate) mod stored_curve;

pub(crate) const SKETCH_TYPE: [u8; 16] = inventor_id(0x9087_4d11);
pub(crate) const TRANSFORM_TYPE: [u8; 16] = inventor_id(0x9087_4d18);
pub(crate) const FACE_PLACEMENT_TYPE: [u8; 16] = inventor_id(0x9087_4d23);
const POINT_TYPE: [u8; 16] = sketch_entity_id(0xce52_df35);
const LINE_TYPE: [u8; 16] = sketch_entity_id(0xce52_df3a);
const CIRCLE_TYPE: [u8; 16] = sketch_entity_id(0xce52_df3b);
pub(crate) const DIRECTION_TYPE: [u8; 16] = sketch_entity_id(0xce52_df40);
const ELLIPSE_TYPE: [u8; 16] = [
    0x60, 0xd4, 0x07, 0x45, 0xd1, 0x11, 0xbe, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const COINCIDENT_TYPE: [u8; 16] = inventor_id(0x9087_4d94);
const PARALLEL_TYPE: [u8; 16] = inventor_id(0x9087_4d95);
const PERPENDICULAR_TYPE: [u8; 16] = inventor_id(0x9087_4d96);
const TANGENT_TYPE: [u8; 16] = inventor_id(0x9087_4d97);
const HORIZONTAL_TYPE: [u8; 16] = inventor_id(0x9087_4d98);
const VERTICAL_TYPE: [u8; 16] = inventor_id(0x9087_4d99);
const HORIZONTAL_DISTANCE_TYPE: [u8; 16] = [
    0x00, 0xc0, 0xac, 0x00, 0xd1, 0x11, 0x5f, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const VERTICAL_DISTANCE_TYPE: [u8; 16] = [
    0x40, 0xff, 0x83, 0x36, 0xd1, 0x11, 0x5f, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const RADIUS_TYPE: [u8; 16] = [
    0x00, 0xb7, 0x1b, 0x67, 0xd1, 0x11, 0x68, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const CIRCLE_PARAMETER_TYPE: [u8; 16] = circle_parameter::TYPE;
const DIAMETER_TYPE: [u8; 16] = [
    0xe0, 0x96, 0xdf, 0x74, 0xd1, 0x11, 0x69, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const CIRCLE_CENTER_TYPE: [u8; 16] = [
    0x00, 0x8c, 0x10, 0xe1, 0xd1, 0x11, 0x02, 0xe6, 0x80, 0x00, 0x6d, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const EQUAL_RADIUS_TYPE: [u8; 16] = [
    0xd0, 0x7d, 0x2c, 0x44, 0xd1, 0x11, 0x89, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const EQUAL_LENGTH_TYPE: [u8; 16] = [
    0xe0, 0xc2, 0x81, 0xc6, 0xd1, 0x11, 0x10, 0xe6, 0x80, 0x00, 0x6e, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const EQUAL_DISTANCE_TYPE: [u8; 16] = [
    0xbc, 0x14, 0x4b, 0x4e, 0xd2, 0x11, 0xfe, 0xa4, 0x60, 0x00, 0x10, 0xb3, 0x89, 0x32, 0xed, 0xb0,
];
const BLOCK_INSTANCE_TYPE: [u8; 16] = [
    0x4c, 0x12, 0xf1, 0x4c, 0x1d, 0x4f, 0x0f, 0xb4, 0xd3, 0xf8, 0x0f, 0x82, 0x44, 0x52, 0x8f, 0xcb,
];
const BLOCK_MEMBER_TYPE: [u8; 16] = [
    0x7e, 0x71, 0xa9, 0x18, 0xee, 0x49, 0x61, 0x2a, 0x26, 0x8c, 0x54, 0x9c, 0x65, 0x84, 0xf7, 0xfe,
];
const BLOCK_GROUP_TYPE: [u8; 16] = [
    0xcf, 0x8d, 0x56, 0xf2, 0x32, 0x4a, 0x27, 0xdd, 0xb6, 0x66, 0xf1, 0x89, 0x4a, 0x9d, 0x16, 0x17,
];
const POLYGON_TYPE: [u8; 16] = [
    0x38, 0x48, 0x53, 0x52, 0x9f, 0x44, 0x52, 0x55, 0xe1, 0xe1, 0xda, 0xb4, 0x10, 0xeb, 0x06, 0xc4,
];
const POLYGON_RELATION_TYPE: [u8; 16] = [
    0x1f, 0x89, 0xdb, 0xfb, 0xd8, 0x47, 0x78, 0xb6, 0xb0, 0x96, 0x72, 0x85, 0xc7, 0xec, 0x8b, 0xb9,
];
const POLYGON_CONTROL_TYPE: [u8; 16] = [
    0x84, 0x5c, 0x3b, 0xbf, 0xd2, 0x11, 0x2a, 0xe9, 0x60, 0x00, 0x4b, 0xb3, 0x89, 0x32, 0xed, 0xb0,
];
const DISTANCE_TYPE: [u8; 16] = [
    0x58, 0x85, 0x05, 0x11, 0xd2, 0x11, 0xe3, 0x95, 0x60, 0x00, 0x0c, 0xb3, 0x89, 0x32, 0xed, 0xb0,
];
const ANGLE_TYPE: [u8; 16] = [
    0x10, 0x0a, 0x0d, 0x59, 0xd1, 0x11, 0xca, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const MIDPOINT_TYPE: [u8; 16] = sketch_entity_id(0x21e8_70bf);
const FIX_TYPE: [u8; 16] = [
    0xb0, 0x7b, 0x17, 0x0f, 0xd1, 0x11, 0x96, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const HORIZONTAL_ALIGNMENT_TYPE: [u8; 16] = [
    0xc0, 0xa3, 0x55, 0x8f, 0xd1, 0x11, 0x5e, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const VERTICAL_ALIGNMENT_TYPE: [u8; 16] = [
    0x50, 0x52, 0xda, 0x64, 0xd1, 0x11, 0x5e, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const COLLINEAR_TYPE: [u8; 16] = [
    0xe0, 0x7b, 0x9a, 0x5a, 0xd1, 0x11, 0x5d, 0xe0, 0x80, 0x00, 0x66, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];
const SYMMETRIC_TYPE: [u8; 16] = [
    0x10, 0x7c, 0xdd, 0x0d, 0xd1, 0x11, 0x9c, 0xe6, 0x80, 0x00, 0x6f, 0xb1, 0xe1, 0x35, 0x54, 0xc7,
];

pub(crate) const fn sketch_entity_id(time_low: u32) -> [u8; 16] {
    crate::pmdc::guid_with_tail(
        time_low,
        [
            0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
        ],
    )
}

#[derive(Debug, Default)]
pub(crate) struct SketchInventory {
    pub(crate) sketches: Vec<PmDcSketch>,
    pub(crate) entities: Vec<PmDcSketchEntity>,
    pub(crate) transforms: Vec<PmDcTransform>,
    pub(crate) directions: Vec<PmDcDirection>,
    pub(crate) constraints: Vec<PmDcSketchConstraint>,
    pub(crate) projection_links: Vec<Located<projection::ProjectionLinkPayload>>,
    pub(crate) edge_items: Vec<Located<projection::EdgeItemPayload>>,
    pub(crate) selector_sources: Vec<Located<projection::SelectorSourcePayload>>,
    pub(crate) text_members: Vec<text::TextMember>,
    pub(crate) patterns: Vec<pattern::PmDcSketchPattern>,
    pub(crate) block_definitions: Vec<block::PmDcBlockDefinition>,
    pub(crate) block_folders: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) issues: Vec<RecordIssue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcSketchConstraintPayload {
    save_version_major: u8,
    pub(crate) header: PmDcConstraintHeader,
    pub(crate) kind: PmDcSketchConstraintKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcConstraintHeader {
    pub(crate) content: PmDcContentHeader,
    state: i32,
    pub(crate) group: PmDcReference,
    pub(crate) scalar_map: PmDcReferenceScalarMap,
    pub(crate) reference_map: PmDcReferencePairMap,
    /// Absent in a sketch-block group, whose list follows the maps.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter"
    )]
    pub(crate) parameter: Option<PmDcReference>,
}

cadmpeg_core::named_optional_field!(deserialize_parameter, PmDcReference, "parameter");

type PmDcReferenceScalarMap = crate::pmdc::PmDcPairedMap<FiniteReal>;
type PmDcReferencePairMap = crate::pmdc::PmDcPairedMap<PmDcReference>;

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum PmDcSketchConstraintKind {
    SplinePoint {
        spline: PmDcReference,
        point: PmDcReference,
    },
    Coincident {
        first: PmDcReference,
        second: PmDcReference,
    },
    Parallel {
        first: PmDcReference,
        second: PmDcReference,
        orientation: u16,
    },
    Perpendicular {
        first: PmDcReference,
        second: PmDcReference,
        orientation: u16,
    },
    Tangent {
        first: PmDcReference,
        second: PmDcReference,
        extension: Option<u32>,
    },
    Horizontal {
        entity: PmDcReference,
        state: u8,
    },
    Vertical {
        entity: PmDcReference,
        state: u8,
    },
    HorizontalDistance {
        first: PmDcReference,
        second: PmDcReference,
        parameter: PmDcReference,
        values: [u32; 4],
    },
    VerticalDistance {
        first: PmDcReference,
        second: PmDcReference,
        parameter: PmDcReference,
        values: [u32; 4],
    },
    Radius {
        state: u32,
        entity: PmDcReference,
        values: [u32; 4],
    },
    Diameter {
        reference: PmDcReference,
        entity: PmDcReference,
        values: [u32; 4],
    },
    /// A parameter bound to one circular entity. The record uses the radius
    /// layout, and its parameter role is unresolved.
    CircleParameter {
        state: u32,
        entity: PmDcReference,
        values: [u32; 4],
    },
    CircleCenter {
        entity: PmDcReference,
        center: PmDcReference,
    },
    EqualRadius {
        first: PmDcReference,
        second: PmDcReference,
    },
    EqualLength {
        first: PmDcReference,
        second: PmDcReference,
    },
    Distance {
        value: u32,
        first: PmDcReference,
        second: PmDcReference,
        values: [FiniteReal; 6],
    },
    Angle {
        value: u32,
        first: PmDcReference,
        second: PmDcReference,
        values: [FiniteReal; 2],
        flags: u16,
    },
    Midpoint {
        entity: PmDcReference,
        point: PmDcReference,
        /// The trailing value of save version 20 and later.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<u32>,
    },
    Fix {
        entity: PmDcReference,
    },
    HorizontalAlignment {
        first: PmDcReference,
        second: PmDcReference,
    },
    VerticalAlignment {
        first: PmDcReference,
        second: PmDcReference,
    },
    Collinear {
        first: PmDcReference,
        second: PmDcReference,
        state: u16,
    },
    Symmetric {
        first: PmDcReference,
        second: PmDcReference,
        axis: PmDcReference,
    },
    PolygonRelation {
        first: PmDcReference,
        second: PmDcReference,
        reference: PmDcReference,
        polygon: [PmDcReference; 2],
        values: [u32; 2],
    },
    BlockGroup {
        members: PmDcReferenceList,
    },
    /// The polygon control relation: it names the polygon's reference entity
    /// and first vertex point and holds a parameter reference in its header.
    PolygonControl {
        value: u32,
        reference: PmDcReference,
        vertex: [PmDcReference; 2],
        position: [FiniteReal; 2],
        flags: cadmpeg_ir::native::bytes::NativeBytes<[u8; 3]>,
    },
    EqualDistance {
        first: [PmDcReference; 2],
        second: [PmDcReference; 2],
    },
}

pub(crate) struct SketchProjection {
    pub(crate) reads: read::SketchReads,
    pub(crate) unresolved_sketches: usize,
    pub(crate) unresolved_entities: usize,
    pub(crate) unresolved_constraints: usize,
    pub(crate) unresolved_construction: usize,
    pub(crate) unresolved_projection_sources: usize,
    pub(crate) native_carrier_conflicts: usize,
    pub(crate) native_degenerate_lines: usize,
    pub(crate) native_rounded_lines: usize,
    pub(crate) assembly_face_sketches: usize,
    pub(crate) assembly_face_entities: usize,
    pub(crate) assembly_face_constraints: usize,
    pub(crate) unprojected_paired: usize,
    pub(crate) relation_map_native: usize,
    pub(crate) relation_parameter_native: usize,
    pub(crate) native_spline_points: usize,
    /// Native identifiers of the entity records without a curve that a
    /// neutral relation or entity states in full.
    pub(crate) stated_records: HashSet<String>,
    sketch_losses: HashMap<SketchId, SketchNativeCounts>,
}

#[derive(Default)]
struct SketchNativeCounts {
    carrier_conflicts: usize,
    degenerate_lines: usize,
    rounded_lines: usize,
    relation_map_native: usize,
    relation_parameter_native: usize,
    unprojected_paired: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcSketchPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) state: i32,
    pub(crate) count_value: u32,
    pub(crate) entities: PmDcReferenceList,
    pub(crate) transform: PmDcReference,
    pub(crate) direction: PmDcReference,
    pub(crate) values: [u32; 2],
    pub(crate) auxiliary: Option<PmDcReferenceList>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "point_tail::SketchEntityWire")]
pub(crate) struct PmDcSketchEntityPayload {
    save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    entity_flags: u32,
    pub(crate) sketch: PmDcReference,
    pub(crate) kind: PmDcSketchEntityKind,
}

impl PmDcSketchEntityPayload {
    pub(crate) fn is_axis_line(&self) -> bool {
        matches!(self.kind, PmDcSketchEntityKind::Line { .. })
            && self.entity_flags & AXIS_LINE_FLAG != 0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum PmDcSketchEntityKind {
    Spline {
        data: Box<spline::SplineRecord>,
    },
    Point {
        position: [FiniteReal; 2],
        endpoint_of: PmDcReferenceList,
        center_of: PmDcReferenceList,
        #[serde(flatten)]
        tail: PointTail,
    },
    Line {
        points: PmDcReferenceList,
        auxiliary: Vec<PmDcReferenceList>,
        origin: [FiniteReal; 2],
        direction: [FiniteReal; 2],
    },
    Circle {
        points: PmDcReferenceList,
        auxiliary: Vec<PmDcReferenceList>,
        center: PmDcReference,
        radius: PositiveReal,
        state: u8,
    },
    Ellipse {
        points: PmDcReferenceList,
        auxiliary: Vec<PmDcReferenceList>,
        center: PmDcReference,
        major_direction: [FiniteReal; 2],
        major_radius: PositiveReal,
        minor_radius: PositiveReal,
        state: u8,
    },
    Polygon {
        reference: PmDcReference,
        value: u32,
    },
    BlockInstance {
        definition: PmDcReference,
        group: PmDcReference,
        masks: [u16; 2],
        placement: [[FiniteReal; 3]; 3],
        value: u32,
    },
    BlockMember {
        instances: PmDcReferenceList,
        member: PmDcReference,
    },
    MemberCurve {
        data: Box<member_curve::MemberCurveRecord>,
    },
}

impl PmDcSketchEntityKind {
    pub(crate) fn record_type_id(&self) -> [u8; 16] {
        match self {
            Self::Spline { .. } => spline::TYPE,
            Self::MemberCurve { .. } => member_curve::TYPE,
            Self::Point { .. } => POINT_TYPE,
            Self::Line { .. } => LINE_TYPE,
            Self::Circle { .. } => CIRCLE_TYPE,
            Self::Ellipse { .. } => ELLIPSE_TYPE,
            Self::Polygon { .. } => POLYGON_TYPE,
            Self::BlockInstance { .. } => BLOCK_INSTANCE_TYPE,
            Self::BlockMember { .. } => BLOCK_MEMBER_TYPE,
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_point_links, PmDcReferenceList, "links");
cadmpeg_core::named_optional_field!(deserialize_point_paired, PointPairedAssociation, "paired");

/// The absent, ordinary, or paired association tail of a sketch point.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "PointTailWire")]
pub(crate) enum PointTail {
    /// The record ends after the center-of list.
    Absent,
    /// A state and a type-2 association list; from segment major version 24,
    /// also a type-2 link list.
    Present {
        state: u32,
        associations: PmDcReferenceList,
        links: Option<PmDcReferenceList>,
    },
    /// The state-2 form of segment major version 24 and later.
    Paired(PointPairedAssociation),
}

#[derive(Serialize)]
struct PointTailRef<'a> {
    state: Option<u32>,
    associations: Option<&'a PmDcReferenceList>,
    #[serde(skip_serializing_if = "Option::is_none")]
    paired: Option<&'a PointPairedAssociation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    links: Option<&'a PmDcReferenceList>,
}

impl Serialize for PointTail {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Absent => PointTailRef {
                state: None,
                associations: None,
                paired: None,
                links: None,
            },
            Self::Present {
                state,
                associations,
                links,
            } => PointTailRef {
                state: Some(*state),
                associations: Some(associations),
                paired: None,
                links: links.as_ref(),
            },
            Self::Paired(paired) => PointTailRef {
                state: Some(2),
                associations: None,
                paired: Some(paired),
                links: None,
            },
        };
        wire.serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct PointTailWire {
    state: Option<u32>,
    associations: Option<PmDcReferenceList>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_point_paired"
    )]
    paired: Option<PointPairedAssociation>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_point_links"
    )]
    links: Option<PmDcReferenceList>,
}

impl From<PointTail> for PointTailWire {
    fn from(tail: PointTail) -> Self {
        match tail {
            PointTail::Absent => Self {
                state: None,
                associations: None,
                paired: None,
                links: None,
            },
            PointTail::Present {
                state,
                associations,
                links,
            } => Self {
                state: Some(state),
                associations: Some(associations),
                paired: None,
                links,
            },
            PointTail::Paired(paired) => Self {
                state: Some(2),
                associations: None,
                paired: Some(paired),
                links: None,
            },
        }
    }
}

impl TryFrom<PointTailWire> for PointTail {
    type Error = &'static str;

    fn try_from(wire: PointTailWire) -> Result<Self, Self::Error> {
        match (wire.state, wire.associations, wire.paired, wire.links) {
            (Some(2), None, Some(paired), None) => Ok(Self::Paired(paired)),
            (Some(state), Some(associations), None, links) if state != 2 || links.is_none() => {
                Ok(Self::Present {
                    state,
                    associations,
                    links,
                })
            }
            (None, None, None, None) => Ok(Self::Absent),
            _ => Err("point state and association form disagree"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "PmDcTransformPayloadWire")]
pub(crate) struct PmDcTransformPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) prefix_present: bool,
    pub(crate) matrix: CompactMatrix,
}

impl Serialize for PmDcTransformPayload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(6))?;
        let (value_mask, zero_mask) = self.matrix.masks();
        map.serialize_entry("save_version_major", &self.save_version_major)?;
        map.serialize_entry("header", &self.header)?;
        map.serialize_entry("prefix", &self.prefix_present.then_some(TRANSFORM_PREFIX))?;
        map.serialize_entry("value_mask", &value_mask)?;
        map.serialize_entry("zero_mask", &zero_mask)?;
        map.serialize_entry("matrix", &self.matrix.rows())?;
        map.end()
    }
}

#[derive(Serialize, Deserialize)]
struct PmDcTransformPayloadWire {
    save_version_major: u8,
    header: PmDcContentHeader,
    prefix: Option<u32>,
    #[serde(flatten)]
    matrix: CompactMatrix,
}

impl From<PmDcTransformPayload> for PmDcTransformPayloadWire {
    fn from(value: PmDcTransformPayload) -> Self {
        Self {
            save_version_major: value.save_version_major,
            header: value.header,
            prefix: value.prefix_present.then_some(TRANSFORM_PREFIX),
            matrix: value.matrix,
        }
    }
}

impl TryFrom<PmDcTransformPayloadWire> for PmDcTransformPayload {
    type Error = &'static str;

    fn try_from(wire: PmDcTransformPayloadWire) -> Result<Self, Self::Error> {
        let prefix_present = match wire.prefix {
            None => false,
            Some(TRANSFORM_PREFIX) => true,
            Some(_) => return Err("transform prefix must be 515 or null"),
        };
        Ok(Self {
            save_version_major: wire.save_version_major,
            header: wire.header,
            prefix_present,
            matrix: wire.matrix,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcDirectionPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    pub(crate) parameter: FiniteReal,
    pub(crate) extension: Option<u32>,
    pub(crate) direction: [FiniteReal; 3],
}

impl PmDcDirectionPayload {
    pub(crate) fn unit(&self) -> Option<UnitVector3> {
        let [x, y, z] = self.direction.map(FiniteReal::get);
        UnitVector3::normalized(Vector3::new(x, y, z))
    }

    /// Whether the record stores a direction and no other operand.
    pub(crate) fn is_plain(&self) -> bool {
        self.entity_flags == 0
            && self.parameter.get() == 0.0
            && self.extension.is_none_or(|value| value == 0)
    }
}

pub(crate) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<SketchInventory, CodecError> {
    let mut inventory = SketchInventory::default();
    for (segment, version, table) in
        document.readable_tables(&[SegmentKind::PmDc, SegmentKind::AmDc])
    {
        for record in &table.records {
            if segment.kind == SegmentKind::PmDc && record.type_id == block::FOLDER_TYPE {
                push_identity(
                    ctx,
                    &mut inventory.block_folders,
                    segment.pair.token.key(),
                    record,
                    "admit Inventor PmDc sketch block folder",
                )?;
                continue;
            }
            if text::is_text_member_type(record.type_id) {
                ctx.charge_entities(1, "admit Inventor PmDc sketch text member")?;
                inventory.text_members.push(text::TextMember {
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    box_member: None,
                    role_failures: Vec::new(),
                    parsed: None,
                });
                continue;
            }
            let is_box = box_member::is_box_member_type(record.type_id);
            if is_box || group_member::is_group_member_type(record.type_id) {
                let admitted = if is_box {
                    box_member::admit(record.type_id, record.payload, version).map(Some)
                } else {
                    group_member::admit(record.type_id, record.payload, version).map(|()| None)
                };
                match admitted {
                    Ok(box_member) => {
                        ctx.charge_entities(
                            1,
                            if is_box {
                                "admit Inventor PmDc sketch box member"
                            } else {
                                "admit Inventor PmDc sketch group member"
                            },
                        )?;
                        inventory.text_members.push(text::TextMember {
                            segment_token: segment.pair.token.key().clone(),
                            record_ordinal: record.ordinal,
                            box_member,
                            role_failures: Vec::new(),
                            parsed: None,
                        });
                    }
                    Err(error) => RecordIssue::admit(
                        ctx,
                        &mut inventory.issues,
                        RecordIssueFamily::Sketch {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc sketch issue",
                        error,
                    )?,
                }
                continue;
            }
            let Some(tag) = SketchRecordTag::from_type_id(record.type_id) else {
                continue;
            };
            let result = match tag {
                SketchRecordTag::Sketch => {
                    parse_sketch(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.sketches,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc sketch record",
                        )
                    })
                }
                SketchRecordTag::Spline => {
                    spline::parse(ctx, record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.entities,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc spline record",
                        )
                    })
                }
                SketchRecordTag::MemberCurve => member_curve::parse(ctx, record.payload, version)
                    .and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.entities,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc rational curve record",
                        )
                    }),
                SketchRecordTag::Entity(entity) => parse_entity(entity, record.payload, version)
                    .and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.entities,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc sketch entity record",
                        )
                    }),
                SketchRecordTag::Transform => {
                    parse_transform(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.transforms,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc transform record",
                        )
                    })
                }
                SketchRecordTag::Direction => {
                    parse_direction(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.directions,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc direction record",
                        )
                    })
                }
                SketchRecordTag::ProjectionLink => projection::parse_link(record.payload, version)
                    .and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.projection_links,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc projection link record",
                        )
                    }),
                SketchRecordTag::EdgeItem => projection::parse_edge_item(record.payload, version)
                    .and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.edge_items,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc edge item record",
                        )
                    }),
                SketchRecordTag::SelectorSource => {
                    projection::parse_selector_source(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.selector_sources,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc edge selector record",
                        )
                    })
                }
                SketchRecordTag::Pattern => {
                    pattern::parse(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.patterns,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc sketch pattern record",
                        )
                    })
                }
                SketchRecordTag::BlockDefinition => {
                    // The block definitions of an assembly sketch stay native.
                    if segment.kind != SegmentKind::PmDc {
                        continue;
                    }
                    block::parse_definition(record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.block_definitions,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc sketch block definition record",
                        )
                    })
                }
                SketchRecordTag::Constraint(constraint) => {
                    parse_constraint(constraint, record.payload, version).and_then(|value| {
                        push_record(
                            ctx,
                            &mut inventory.constraints,
                            value,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc sketch constraint record",
                        )
                    })
                }
            };
            if let Err(error) = result {
                RecordIssue::admit(
                    ctx,
                    &mut inventory.issues,
                    RecordIssueFamily::Sketch {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc sketch issue",
                    error,
                )?;
            }
        }
    }
    box_member::check_roles(&mut inventory);
    text::admit_members(ctx, document, &mut inventory);
    member_curve::resolve_referents(ctx, document, &mut inventory)?;
    Ok(inventory)
}

const NARROW_COUNT_SKETCH_MAJOR: u8 = 10;

pub(crate) fn parse_sketch(source: View<'_>, version: u8) -> Result<PmDcSketchPayload, CodecError> {
    crate::pmdc::parse_state_record(
        source,
        version,
        "sketch state",
        "sketch",
        |cursor, header, state| {
            // Segment major version 10 stores the count value as a u16.
            let count_value = if version == NARROW_COUNT_SKETCH_MAJOR {
                u32::from(cursor.u16("sketch count value")?)
            } else {
                cursor.u32("sketch count value")?
            };
            let entities = reference_list(cursor, 8, "sketch entity array")?;
            let transform = cursor.reference("sketch transform reference")?;
            let direction = cursor.reference("sketch direction reference")?;
            let values = [cursor.u32("sketch value 0")?, cursor.u32("sketch value 1")?];
            let auxiliary = (cursor.remaining() != 0)
                .then(|| reference_list(cursor, 2, "sketch auxiliary list"))
                .transpose()?;
            Ok(PmDcSketchPayload {
                save_version_major: version,
                header,
                state,
                count_value,
                entities,
                transform,
                direction,
                values,
                auxiliary,
            })
        },
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FacePlacementPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) transform: PmDcReference,
}

pub(crate) fn parse_face_placement(
    source: View<'_>,
    version: u8,
) -> Result<FacePlacementPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let transform = cursor.reference("face placement transform reference")?;
    Ok(FacePlacementPayload {
        save_version_major: version,
        header,
        transform,
    })
}

#[derive(Clone, Copy)]
enum SketchEntityTag {
    Point,
    Line,
    Circle,
    Ellipse,
    Polygon,
    BlockInstance,
    BlockMember,
}

impl SketchEntityTag {
    fn from_type_id(type_id: [u8; 16]) -> Option<Self> {
        match type_id {
            POINT_TYPE => Some(Self::Point),
            LINE_TYPE => Some(Self::Line),
            CIRCLE_TYPE => Some(Self::Circle),
            ELLIPSE_TYPE => Some(Self::Ellipse),
            POLYGON_TYPE => Some(Self::Polygon),
            BLOCK_INSTANCE_TYPE => Some(Self::BlockInstance),
            BLOCK_MEMBER_TYPE => Some(Self::BlockMember),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum SketchConstraintTag {
    Coincident,
    Parallel,
    Perpendicular,
    Tangent,
    Horizontal,
    Vertical,
    HorizontalDistance,
    VerticalDistance,
    Radius,
    Diameter,
    CircleParameter,
    CircleCenter,
    EqualRadius,
    EqualLength,
    Distance,
    Angle,
    Midpoint,
    Fix,
    HorizontalAlignment,
    VerticalAlignment,
    Collinear,
    Symmetric,
    PolygonRelation,
    PolygonControl,
    BlockGroup,
    EqualDistance,
    SplinePoint,
}

impl SketchConstraintTag {
    fn from_type_id(type_id: [u8; 16]) -> Option<Self> {
        match type_id {
            spline::POINT_RELATION_TYPE => Some(Self::SplinePoint),
            COINCIDENT_TYPE => Some(Self::Coincident),
            PARALLEL_TYPE => Some(Self::Parallel),
            PERPENDICULAR_TYPE => Some(Self::Perpendicular),
            TANGENT_TYPE => Some(Self::Tangent),
            HORIZONTAL_TYPE => Some(Self::Horizontal),
            VERTICAL_TYPE => Some(Self::Vertical),
            HORIZONTAL_DISTANCE_TYPE => Some(Self::HorizontalDistance),
            VERTICAL_DISTANCE_TYPE => Some(Self::VerticalDistance),
            RADIUS_TYPE => Some(Self::Radius),
            DIAMETER_TYPE => Some(Self::Diameter),
            CIRCLE_PARAMETER_TYPE => Some(Self::CircleParameter),
            CIRCLE_CENTER_TYPE => Some(Self::CircleCenter),
            EQUAL_RADIUS_TYPE => Some(Self::EqualRadius),
            EQUAL_LENGTH_TYPE => Some(Self::EqualLength),
            DISTANCE_TYPE => Some(Self::Distance),
            ANGLE_TYPE => Some(Self::Angle),
            MIDPOINT_TYPE => Some(Self::Midpoint),
            FIX_TYPE => Some(Self::Fix),
            HORIZONTAL_ALIGNMENT_TYPE => Some(Self::HorizontalAlignment),
            VERTICAL_ALIGNMENT_TYPE => Some(Self::VerticalAlignment),
            COLLINEAR_TYPE => Some(Self::Collinear),
            SYMMETRIC_TYPE => Some(Self::Symmetric),
            POLYGON_RELATION_TYPE => Some(Self::PolygonRelation),
            POLYGON_CONTROL_TYPE => Some(Self::PolygonControl),
            BLOCK_GROUP_TYPE => Some(Self::BlockGroup),
            EQUAL_DISTANCE_TYPE => Some(Self::EqualDistance),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum SketchRecordTag {
    Spline,
    MemberCurve,
    Sketch,
    Transform,
    Direction,
    ProjectionLink,
    EdgeItem,
    SelectorSource,
    Pattern,
    BlockDefinition,
    Entity(SketchEntityTag),
    Constraint(SketchConstraintTag),
}

impl SketchRecordTag {
    fn from_type_id(type_id: [u8; 16]) -> Option<Self> {
        match type_id {
            spline::TYPE => Some(Self::Spline),
            member_curve::TYPE => Some(Self::MemberCurve),
            SKETCH_TYPE => Some(Self::Sketch),
            TRANSFORM_TYPE => Some(Self::Transform),
            DIRECTION_TYPE => Some(Self::Direction),
            projection::TYPE => Some(Self::ProjectionLink),
            projection::EDGE_ITEM_TYPE => Some(Self::EdgeItem),
            projection::SELECTOR_TYPE => Some(Self::SelectorSource),
            pattern::TYPE => Some(Self::Pattern),
            block::DEFINITION_TYPE => Some(Self::BlockDefinition),
            _ => SketchEntityTag::from_type_id(type_id)
                .map(Self::Entity)
                .or_else(|| SketchConstraintTag::from_type_id(type_id).map(Self::Constraint)),
        }
    }
}

fn parse_entity(
    tag: SketchEntityTag,
    source: View<'_>,
    version: u8,
) -> Result<PmDcSketchEntityPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("sketch entity flags")?;
    let sketch = cursor.reference("sketch entity sketch reference")?;
    let kind = match tag {
        SketchEntityTag::Point => parse_point(&mut cursor, version)?,
        SketchEntityTag::Line => parse_line(&mut cursor)?,
        SketchEntityTag::Circle => parse_circle(&mut cursor)?,
        SketchEntityTag::Ellipse => parse_ellipse(&mut cursor)?,
        SketchEntityTag::Polygon => PmDcSketchEntityKind::Polygon {
            reference: cursor.reference("polygon reference entity")?,
            value: cursor.u32("polygon value")?,
        },
        SketchEntityTag::BlockInstance => {
            let definition = cursor.reference("block instance definition reference")?;
            let group = cursor.reference("block instance group reference")?;
            let value_mask = cursor.u16("block instance value mask")?;
            let zero_mask = cursor.u16("block instance zero mask")?;
            let mut placement = [[FiniteReal::ZERO; 3]; 3];
            for (index, cell) in placement.iter_mut().flatten().enumerate() {
                let shift = u32::try_from(index).map_err(CodecError::malformed)?;
                let bit = 1_u16.checked_shl(shift).ok_or_else(|| {
                    CodecError::malformed(
                        "Inventor PmDc block instance mask index exceeds u16 width",
                    )
                })?;
                *cell = match (value_mask & bit != 0, zero_mask & bit != 0) {
                    (false, false) => cursor.f64("block instance placement value")?,
                    (true, false) => FiniteReal::ONE,
                    (false, true) => FiniteReal::ZERO,
                    (true, true) => FiniteReal::ONE.negated(),
                };
            }
            if (value_mask | zero_mask) >> 9 != 0 {
                return Err(CodecError::Malformed(
                    "Inventor PmDc block instance mask names a cell outside its 3-by-3 placement"
                        .into(),
                ));
            }
            PmDcSketchEntityKind::BlockInstance {
                definition,
                group,
                masks: [value_mask, zero_mask],
                placement,
                value: cursor.u32("block instance value")?,
            }
        }
        SketchEntityTag::BlockMember => PmDcSketchEntityKind::BlockMember {
            instances: reference_list(&mut cursor, 2, "block member instance list")?,
            member: cursor.reference("block member entity reference")?,
        },
    };
    cursor.finish("sketch entity")?;
    Ok(PmDcSketchEntityPayload {
        save_version_major: version,
        header,
        entity_flags,
        sketch,
        kind,
    })
}

fn parse_point(cursor: &mut Cursor<'_>, version: u8) -> Result<PmDcSketchEntityKind, CodecError> {
    let position = cursor.f64_array("sketch point")?;
    let endpoint_of = reference_list(cursor, 2, "point endpoint-of list")?;
    let center_of = reference_list(cursor, 2, "point center-of list")?;
    let tail = point_tail::parse_tail(cursor, version)?;
    Ok(PmDcSketchEntityKind::Point {
        position,
        endpoint_of,
        center_of,
        tail,
    })
}

fn edge_prefix(
    cursor: &mut Cursor<'_>,
    fixed_tail: usize,
    field: &str,
) -> Result<(PmDcReferenceList, Vec<PmDcReferenceList>), CodecError> {
    let points = reference_list(cursor, 2, "edge point list")?;
    let mut auxiliary = Vec::new();
    let tail8 = fixed_tail
        .checked_add(8)
        .ok_or_else(|| CodecError::malformed("Inventor edge tail size overflow"))?;
    if cursor.remaining() >= tail8 && cursor.peek_u32("edge auxiliary-list marker")? == 0x3000_0002
    {
        auxiliary.push(reference_list(cursor, 2, "edge auxiliary list")?);
    } else if cursor.remaining() >= tail8 {
        let gate = [
            cursor.u32("edge list gate 0")?,
            cursor.u32("edge list gate 1")?,
        ];
        match gate {
            [0, 0] => return close_edge_prefix(cursor, fixed_tail, field, points, auxiliary),
            [1, 0] => {}
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "Inventor PmDc {field} list gate is {gate:?}"
                )));
            }
        }
        auxiliary.push(reference_list(cursor, 2, "edge auxiliary list")?);
        if cursor.remaining() >= tail8
            && cursor.peek_u32("edge auxiliary-list marker")? == 0x3000_0002
        {
            auxiliary.push(reference_list(cursor, 2, "edge auxiliary list")?);
        }
    }
    close_edge_prefix(cursor, fixed_tail, field, points, auxiliary)
}

fn close_edge_prefix(
    cursor: &Cursor<'_>,
    fixed_tail: usize,
    field: &str,
    points: PmDcReferenceList,
    auxiliary: Vec<PmDcReferenceList>,
) -> Result<(PmDcReferenceList, Vec<PmDcReferenceList>), CodecError> {
    if cursor.remaining() != fixed_tail {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc {field} has {} bytes before its fixed tail, expected {fixed_tail}",
            cursor.remaining()
        )));
    }
    Ok((points, auxiliary))
}

fn parse_line(cursor: &mut Cursor<'_>) -> Result<PmDcSketchEntityKind, CodecError> {
    let (points, auxiliary) = edge_prefix(cursor, 32, "line")?;
    let origin = cursor.f64_array("line origin")?;
    let direction = cursor.f64_array("line direction")?;
    Ok(PmDcSketchEntityKind::Line {
        points,
        auxiliary,
        origin,
        direction,
    })
}

fn parse_circle(cursor: &mut Cursor<'_>) -> Result<PmDcSketchEntityKind, CodecError> {
    let (points, auxiliary) = edge_prefix(cursor, 13, "circle")?;
    let center = cursor.reference("circle center reference")?;
    let radius = cursor.positive_f64("circle radius")?;
    let state = cursor.u8("circle state")?;
    Ok(PmDcSketchEntityKind::Circle {
        points,
        auxiliary,
        center,
        radius,
        state,
    })
}

fn parse_ellipse(cursor: &mut Cursor<'_>) -> Result<PmDcSketchEntityKind, CodecError> {
    let (points, auxiliary) = edge_prefix(cursor, 37, "ellipse")?;
    let center = cursor.reference("ellipse center reference")?;
    let major_direction = cursor.f64_array("ellipse major direction")?;
    let major_radius = cursor.positive_f64("ellipse major radius")?;
    let minor_radius = cursor.positive_f64("ellipse minor radius")?;
    let state = cursor.u8("ellipse state")?;
    Ok(PmDcSketchEntityKind::Ellipse {
        points,
        auxiliary,
        center,
        major_direction,
        major_radius,
        minor_radius,
        state,
    })
}

fn parse_transform(source: View<'_>, version: u8) -> Result<PmDcTransformPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let (prefix_present, matrix) = cursor.prefixed_matrix()?;
    cursor.finish("transform")?;
    Ok(PmDcTransformPayload {
        save_version_major: version,
        header,
        prefix_present,
        matrix,
    })
}

fn parse_direction(source: View<'_>, version: u8) -> Result<PmDcDirectionPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("direction entity flags")?;
    let parameter = cursor.f64("direction parameter")?;
    let extension = match cursor.remaining() {
        24 => None,
        28 => Some(cursor.u32("direction extension value")?),
        remaining => {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc direction has {remaining} bytes before its vector"
            )));
        }
    };
    let direction = cursor.f64_array("direction vector")?;
    cursor.finish("direction")?;
    Ok(PmDcDirectionPayload {
        save_version_major: version,
        header,
        entity_flags,
        parameter,
        extension,
        direction,
    })
}

fn reference_scalar_map(cursor: &mut Cursor<'_>) -> Result<PmDcReferenceScalarMap, CodecError> {
    crate::pmdc::paired_map(
        cursor,
        12,
        "constraint scalar map",
        "constraint scalar-map key",
        |cursor| cursor.f64("constraint scalar-map value"),
        "Inventor PmDc scalar map metadata disagrees with length",
    )
}

fn reference_pair_map(cursor: &mut Cursor<'_>) -> Result<PmDcReferencePairMap, CodecError> {
    crate::pmdc::paired_map(
        cursor,
        8,
        "constraint reference map",
        "constraint reference-map key",
        |cursor| cursor.reference("constraint reference-map value"),
        "Inventor PmDc pair map metadata disagrees with length",
    )
}

fn parse_constraint_header(
    cursor: &mut Cursor<'_>,
    version: u8,
    with_parameter: bool,
) -> Result<PmDcConstraintHeader, CodecError> {
    let content = state_content_header(cursor, version)?;
    let state = cursor.u32("constraint state")?.cast_signed();
    let group = cursor.reference("constraint group reference")?;
    let (scalar_map, reference_map) = if version <= 16 {
        (
            PmDcReferenceScalarMap::empty(),
            PmDcReferencePairMap::empty(),
        )
    } else {
        (reference_scalar_map(cursor)?, reference_pair_map(cursor)?)
    };
    Ok(PmDcConstraintHeader {
        content,
        state,
        group,
        scalar_map,
        reference_map,
        parameter: with_parameter
            .then(|| cursor.reference("constraint parameter reference"))
            .transpose()?,
    })
}

fn parse_constraint(
    tag: SketchConstraintTag,
    source: View<'_>,
    version: u8,
) -> Result<PmDcSketchConstraintPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = parse_constraint_header(
        &mut cursor,
        version,
        !matches!(tag, SketchConstraintTag::BlockGroup),
    )?;
    let kind = match tag {
        SketchConstraintTag::SplinePoint => PmDcSketchConstraintKind::SplinePoint {
            spline: cursor.reference("spline point curve reference")?,
            point: cursor.reference("spline point reference")?,
        },
        SketchConstraintTag::Coincident => PmDcSketchConstraintKind::Coincident {
            first: cursor.reference("coincident constraint first reference")?,
            second: cursor.reference("coincident constraint second reference")?,
        },
        SketchConstraintTag::Parallel => PmDcSketchConstraintKind::Parallel {
            first: cursor.reference("parallel constraint first reference")?,
            second: cursor.reference("parallel constraint second reference")?,
            orientation: cursor.u16("parallel constraint orientation")?,
        },
        SketchConstraintTag::Perpendicular => PmDcSketchConstraintKind::Perpendicular {
            first: cursor.reference("perpendicular constraint first reference")?,
            second: cursor.reference("perpendicular constraint second reference")?,
            orientation: cursor.u16("perpendicular constraint orientation")?,
        },
        SketchConstraintTag::Tangent => PmDcSketchConstraintKind::Tangent {
            first: cursor.reference("tangent constraint first reference")?,
            second: cursor.reference("tangent constraint second reference")?,
            extension: (cursor.remaining() == 4)
                .then(|| cursor.u32("tangent constraint extension"))
                .transpose()?,
        },
        SketchConstraintTag::Horizontal => PmDcSketchConstraintKind::Horizontal {
            entity: cursor.reference("horizontal constraint entity reference")?,
            state: cursor.u8("horizontal constraint state")?,
        },
        SketchConstraintTag::Vertical => PmDcSketchConstraintKind::Vertical {
            entity: cursor.reference("vertical constraint entity reference")?,
            state: cursor.u8("vertical constraint state")?,
        },
        SketchConstraintTag::HorizontalDistance => {
            let (first, second, parameter, values) = distance_constraint_fields(&mut cursor)?;
            PmDcSketchConstraintKind::HorizontalDistance {
                first,
                second,
                parameter,
                values,
            }
        }
        SketchConstraintTag::VerticalDistance => {
            let (first, second, parameter, values) = distance_constraint_fields(&mut cursor)?;
            PmDcSketchConstraintKind::VerticalDistance {
                first,
                second,
                parameter,
                values,
            }
        }
        SketchConstraintTag::Radius => PmDcSketchConstraintKind::Radius {
            state: cursor.u32("radius constraint state")?,
            entity: cursor.reference("radius constraint entity reference")?,
            values: cursor.u32_array::<4>("radius constraint values")?,
        },
        SketchConstraintTag::Diameter => PmDcSketchConstraintKind::Diameter {
            reference: cursor.reference("diameter constraint reference")?,
            entity: cursor.reference("diameter constraint entity reference")?,
            values: cursor.u32_array::<4>("diameter constraint values")?,
        },
        SketchConstraintTag::CircleParameter => PmDcSketchConstraintKind::CircleParameter {
            state: cursor.u32("circle parameter state")?,
            entity: cursor.reference("circle parameter entity reference")?,
            values: cursor.u32_array::<4>("circle parameter values")?,
        },
        SketchConstraintTag::CircleCenter => PmDcSketchConstraintKind::CircleCenter {
            entity: cursor.reference("circle-center constraint entity reference")?,
            center: cursor.reference("circle-center constraint center reference")?,
        },
        SketchConstraintTag::EqualRadius => PmDcSketchConstraintKind::EqualRadius {
            first: cursor.reference("equal-radius constraint first reference")?,
            second: cursor.reference("equal-radius constraint second reference")?,
        },
        SketchConstraintTag::EqualLength => PmDcSketchConstraintKind::EqualLength {
            first: cursor.reference("equal-length constraint first reference")?,
            second: cursor.reference("equal-length constraint second reference")?,
        },
        SketchConstraintTag::Distance => PmDcSketchConstraintKind::Distance {
            value: cursor.u32("distance dimension value")?,
            first: cursor.reference("distance dimension first reference")?,
            second: cursor.reference("distance dimension second reference")?,
            values: cursor.f64_array("distance dimension values")?,
        },
        SketchConstraintTag::Angle => PmDcSketchConstraintKind::Angle {
            value: cursor.u32("angle dimension value")?,
            first: cursor.reference("angle dimension first reference")?,
            second: cursor.reference("angle dimension second reference")?,
            values: cursor.f64_array("angle dimension values")?,
            flags: cursor.u16("angle dimension flags")?,
        },
        SketchConstraintTag::Midpoint => PmDcSketchConstraintKind::Midpoint {
            entity: cursor.reference("midpoint constraint entity reference")?,
            point: cursor.reference("midpoint constraint point reference")?,
            value: (version >= MIDPOINT_VALUE_VERSION)
                .then(|| cursor.u32("midpoint constraint value"))
                .transpose()?,
        },
        SketchConstraintTag::Fix => PmDcSketchConstraintKind::Fix {
            entity: cursor.reference("fix constraint entity reference")?,
        },
        SketchConstraintTag::HorizontalAlignment => PmDcSketchConstraintKind::HorizontalAlignment {
            first: cursor.reference("horizontal alignment first reference")?,
            second: cursor.reference("horizontal alignment second reference")?,
        },
        SketchConstraintTag::VerticalAlignment => PmDcSketchConstraintKind::VerticalAlignment {
            first: cursor.reference("vertical alignment first reference")?,
            second: cursor.reference("vertical alignment second reference")?,
        },
        SketchConstraintTag::Collinear => PmDcSketchConstraintKind::Collinear {
            first: cursor.reference("collinear constraint first reference")?,
            second: cursor.reference("collinear constraint second reference")?,
            state: cursor.u16("collinear constraint state")?,
        },
        SketchConstraintTag::Symmetric => PmDcSketchConstraintKind::Symmetric {
            first: cursor.reference("symmetric constraint first reference")?,
            second: cursor.reference("symmetric constraint second reference")?,
            axis: cursor.reference("symmetric constraint axis reference")?,
        },
        SketchConstraintTag::EqualDistance => PmDcSketchConstraintKind::EqualDistance {
            first: [
                cursor.reference("equal-distance first pair first reference")?,
                cursor.reference("equal-distance first pair second reference")?,
            ],
            second: [
                cursor.reference("equal-distance second pair first reference")?,
                cursor.reference("equal-distance second pair second reference")?,
            ],
        },
        SketchConstraintTag::BlockGroup => PmDcSketchConstraintKind::BlockGroup {
            members: reference_list(&mut cursor, 2, "block group member list")?,
        },
        SketchConstraintTag::PolygonControl => {
            let value = cursor.u32("polygon control value")?;
            let reference = cursor.reference("polygon control reference entity")?;
            let vertex = [
                cursor.reference("polygon control vertex reference")?,
                cursor.reference("polygon control second vertex reference")?,
            ];
            PmDcSketchConstraintKind::PolygonControl {
                value,
                reference,
                vertex,
                position: cursor.f64_array("polygon control vertex position")?,
                flags: cadmpeg_ir::native::bytes::NativeBytes::new([
                    cursor.u8("polygon control first flag")?,
                    cursor.u8("polygon control second flag")?,
                    cursor.u8("polygon control third flag")?,
                ]),
            }
        }
        SketchConstraintTag::PolygonRelation => PmDcSketchConstraintKind::PolygonRelation {
            first: cursor.reference("polygon relation first reference")?,
            second: cursor.reference("polygon relation second reference")?,
            reference: cursor.reference("polygon relation reference entity")?,
            polygon: [
                cursor.reference("polygon relation polygon reference")?,
                cursor.reference("polygon relation second polygon reference")?,
            ],
            values: cursor.u32_array::<2>("polygon relation values")?,
        },
    };
    cursor.finish("sketch constraint")?;
    Ok(PmDcSketchConstraintPayload {
        save_version_major: version,
        header,
        kind,
    })
}

fn distance_constraint_fields(
    cursor: &mut Cursor<'_>,
) -> Result<(PmDcReference, PmDcReference, PmDcReference, [u32; 4]), CodecError> {
    let first = cursor.reference("distance constraint first reference")?;
    let second = cursor.reference("distance constraint second reference")?;
    let parameter = cursor.reference("distance constraint parameter reference")?;
    let values = cursor.u32_array::<4>("distance constraint values")?;
    Ok((first, second, parameter, values))
}

fn count_removed(unresolved: usize, before: usize, after: usize) -> Result<usize, CodecError> {
    let removed = before
        .checked_sub(after)
        .ok_or_else(|| CodecError::malformed("Inventor projected count exceeds prior count"))?;
    unresolved
        .checked_add(removed)
        .ok_or_else(|| CodecError::malformed("Inventor unresolved count overflows"))
}

fn checked_inc(count: &mut usize, what: &str) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed(format_args!("{what} overflows")))?;
    Ok(())
}

fn release_admitted(unresolved: usize, admitted: usize) -> Result<usize, CodecError> {
    unresolved.checked_sub(admitted).ok_or_else(|| {
        CodecError::malformed("Inventor admitted sketch records exceed the unresolved count")
    })
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inventory: &SketchInventory,
    parameters: &[crate::design::ReadParameter],
) -> Result<SketchProjection, CodecError> {
    let raw_sketches = record_index(&inventory.sketches);
    let raw_entities = record_index(&inventory.entities);
    let transforms = record_index(&inventory.transforms);
    let directions = record_index(&inventory.directions);
    let raw_constraints = record_index(&inventory.constraints);
    let projection_links = unique_index(inventory.projection_links.iter().filter_map(|record| {
        let ordinal = record.curve.index().checked_sub(1)?;
        Some(((record.identity.segment_token.as_str(), ordinal), record))
    }));
    let edge_items = record_index(&inventory.edge_items);
    let selector_sources = unique_index(inventory.selector_sources.iter().map(|record| {
        (
            (record.identity.segment_token.as_str(), record.source_index),
            record,
        )
    }));
    let projected_edge = |entity: &PmDcSketchEntity| -> Option<u32> {
        let token = entity.identity.segment_token.as_str();
        let key = (token, entity.identity.record_ordinal);
        let link = projection_links.get(&key).and_then(Option::as_ref)?;
        if Some(link.kind) != projection::kind_code(&entity.identity.type_id) {
            return None;
        }
        let item_ordinal = link.edge_item.index().checked_sub(1)?;
        let item = edge_items
            .get(&(token, item_ordinal))
            .and_then(Option::as_ref)?;
        if item.index_value != -1 || item.value != 0 {
            return None;
        }
        let [source] = item.indices.values() else {
            return None;
        };
        selector_sources
            .get(&(token, *source))
            .and_then(Option::as_ref)
            .map(|_| *source)
    };
    let line_keys = |matches: &dyn Fn(&PmDcSketchEntity) -> bool| {
        inventory
            .entities
            .iter()
            .filter(|entity| matches(entity))
            .map(|entity| {
                (
                    entity.identity.segment_token.as_str(),
                    entity.identity.record_ordinal,
                )
            })
            .collect::<HashSet<_>>()
    };
    let conflicted_lines = line_keys(&|entity| {
        construction_carrier_conflict(entity, |token, reference| {
            resolve_point(token, reference, &raw_entities)
        })
    });
    let degenerate_lines = line_keys(&|entity| {
        degenerate_line(entity, |token, reference| {
            resolve_point(token, reference, &raw_entities)
        })
    });
    let rounded_lines = line_keys(&|entity| {
        rounded_degenerate_line(entity, |token, reference| {
            resolve_point(token, reference, &raw_entities)
        })
    });
    let line_decision = |entity: &PmDcSketchEntity| {
        let key = (
            entity.identity.segment_token.as_str(),
            entity.identity.record_ordinal,
        );
        read::line_decision(&key, &conflicted_lines, &degenerate_lines, &rounded_lines)
    };
    let native_lines = conflicted_lines
        .union(&degenerate_lines)
        .copied()
        .collect::<HashSet<_>>();
    let polygons = polygon::classify(inventory);
    let native_constraint_keys = raw_constraints
        .iter()
        .filter_map(|(key, source)| {
            let source = source.as_ref()?;
            curve::relation_stays_native(source, |reference| {
                reference
                    .record_ordinal()
                    .and_then(|ordinal| {
                        raw_entities.get(&(source.identity.segment_token.as_str(), ordinal))
                    })
                    .and_then(Option::as_ref)
                    .is_some_and(|entity| {
                        curve::is_non_geometric(entity)
                            || native_lines.contains(&(
                                entity.identity.segment_token.as_str(),
                                entity.identity.record_ordinal,
                            ))
                    })
            })
            .then_some(*key)
        })
        .filter(|key| !polygons.line_relations.contains(key))
        .collect::<HashSet<_>>();
    let block_definitions = record_index(&inventory.block_definitions);
    let circle_parameter_keys = circle_parameter::admitted_keys(inventory);
    let text_keys = inventory
        .text_members
        .iter()
        .map(|member| (member.segment_token.as_str(), member.record_ordinal))
        .collect::<HashSet<_>>();
    let mut parameter_index = HashMap::new();
    for parameter in parameters {
        parameter_index.insert(parameter.native_ref.clone(), parameter.id.clone());
    }
    let parameter_kinds = parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), read::quantity(parameter.dimension)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let parameter_numbers = parameters
        .iter()
        .filter_map(|parameter| Some((parameter.id.clone(), parameter.number?)))
        .collect::<std::collections::BTreeMap<_, _>>();

    let mut read_entities = Vec::new();
    let mut block_curves = Vec::new();
    let mut placed_by_sketch = HashMap::<_, Vec<usize>>::new();
    let mut definitions = HashMap::<_, Vec<_>>::new();
    for entity in &inventory.entities {
        if curve::is_curve(entity) {
            definitions
                .entry((
                    entity.identity.segment_token.as_str(),
                    entity.sketch.index(),
                ))
                .or_default()
                .push(entity);
        }
    }
    for curves in definitions.values_mut() {
        curves.sort_by_key(|entity| entity.identity.record_ordinal);
    }
    let mut projected_edges: Vec<(String, u32)> = Vec::new();
    let mut unresolved_projection_sources = 0usize;
    let mut unresolved_entities = 0usize;
    let mut carrier_conflicts = Vec::new();
    let mut degenerate = Vec::new();
    let mut rounded = Vec::new();
    let members = inventory
        .sketches
        .iter()
        .map(|sketch| {
            sketch
                .entities
                .references()
                .iter()
                .filter_map(|reference| reference.index().checked_sub(1))
                .collect::<HashSet<_>>()
        })
        .collect::<Vec<_>>();
    let mut members_by_key = HashMap::new();
    for (sketch, ordinals) in inventory.sketches.iter().zip(&members) {
        members_by_key.insert(
            (
                sketch.identity.segment_token.as_str(),
                sketch.identity.record_ordinal,
            ),
            ordinals,
        );
    }
    let block_members = inventory
        .block_definitions
        .iter()
        .map(|definition| {
            definition
                .entities
                .references()
                .iter()
                .filter_map(|reference| reference.record_ordinal())
                .collect::<HashSet<_>>()
        })
        .collect::<Vec<_>>();
    for (definition, ordinals) in inventory.block_definitions.iter().zip(&block_members) {
        members_by_key.insert(
            (
                definition.identity.segment_token.as_str(),
                definition.identity.record_ordinal,
            ),
            ordinals,
        );
    }
    let mut placed_instances = Vec::new();
    for entity in &inventory.entities {
        let key = (
            entity.identity.segment_token.as_str(),
            entity.identity.record_ordinal,
        );
        if raw_entities.get(&key).and_then(Option::as_ref).is_none() {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        }
        let Some(sketch_ordinal) = entity.sketch.index().checked_sub(1) else {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        };
        let sketch_key = (entity.identity.segment_token.as_str(), sketch_ordinal);
        let block = block_definitions
            .get(&sketch_key)
            .and_then(Option::as_ref)
            .map(|definition| &definition.identity);
        let Some(sketch) = raw_sketches
            .get(&sketch_key)
            .and_then(Option::as_ref)
            .map(|sketch| &sketch.identity)
            .or(block)
        else {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        };
        if !members_by_key
            .get(&(key.0, sketch_ordinal))
            .is_some_and(|ordinals| ordinals.contains(&key.1))
        {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        }
        if curve::is_non_geometric(entity) {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            if block.is_some() {
                continue;
            }
            if let Some(id) = sketch_id(sketch) {
                let curves = match entity.kind {
                    PmDcSketchEntityKind::BlockInstance { definition, .. } => definitions
                        .get(&(entity.identity.segment_token.as_str(), definition.index()))
                        .map_or(&[][..], Vec::as_slice),
                    _ => &[],
                };
                let count = curves.len();
                ctx.charge_entities(
                    u64::try_from(count).map_err(CodecError::malformed)?,
                    "project Inventor sketch block curves",
                )?;
                if let Some((placed, native)) =
                    place_block_curves(entity, &id, curves, &raw_entities, line_decision)
                {
                    if !placed.is_empty() {
                        placed_by_sketch
                            .entry(id.clone())
                            .or_default()
                            .push(block_curves.len());
                    }
                    placed_instances.push(block::PlacedInstance {
                        record: entity,
                        sketch: id.clone(),
                        curves,
                        complete: native.is_empty(),
                    });
                    block_curves.push(placed);
                    for decision in native {
                        match decision {
                            read::LineDecision::Project => {}
                            read::LineDecision::CarrierConflict => {
                                carrier_conflicts.push(id.clone());
                            }
                            read::LineDecision::Degenerate {
                                rounded: is_rounded,
                            } => {
                                degenerate.push(id.clone());
                                if is_rounded {
                                    rounded.push(id.clone());
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }
        match line_decision(entity) {
            read::LineDecision::Project => {}
            read::LineDecision::CarrierConflict => {
                checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
                if let Some(id) = sketch_id(sketch) {
                    carrier_conflicts.push(id);
                }
                continue;
            }
            read::LineDecision::Degenerate {
                rounded: is_rounded,
            } => {
                checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
                if let Some(id) = sketch_id(sketch) {
                    if is_rounded {
                        rounded.push(id.clone());
                    }
                    degenerate.push(id);
                }
                continue;
            }
        }
        let Some(curve) = read_geometry(entity, &raw_entities) else {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        };
        let (Some(entity_id), Some(sketch_id)) = (entity_id(entity), sketch_id(sketch)) else {
            checked_inc(&mut unresolved_entities, "Inventor unresolved entity count")?;
            continue;
        };
        let read_entity = read::ReadEntity {
            id: entity_id,
            sketch: sketch_id,
            curve,
            construction: stated_construction(entity),
            native_ref: Some(entity.id()),
            endpoint_refs: entity_endpoint_refs(entity, &raw_entities),
        };
        match projected_edge(entity) {
            Some(edge) => projected_edges.push((entity.id(), edge)),
            None => {
                if projection_links
                    .get(&(
                        entity.identity.segment_token.as_str(),
                        entity.identity.record_ordinal,
                    ))
                    .and_then(Option::as_ref)
                    .is_some()
                {
                    checked_inc(
                        &mut unresolved_projection_sources,
                        "Inventor unresolved projection source count",
                    )?;
                }
            }
        }
        ctx.charge_entities(1, "project Inventor sketch entity")?;
        read_entities.push(read_entity);
    }

    let read_by_native = read_entities
        .iter()
        .filter_map(|entity| entity.native_ref.as_deref().map(|native| (native, entity)))
        .collect::<HashMap<_, _>>();
    let mut read_sketches = Vec::new();
    let mut incomplete_sketch_ids = HashSet::new();
    let mut unresolved_sketches = 0usize;
    for sketch in &inventory.sketches {
        let key = (
            sketch.identity.segment_token.as_str(),
            sketch.identity.record_ordinal,
        );
        if raw_sketches.get(&key).and_then(Option::as_ref).is_none() {
            checked_inc(&mut unresolved_sketches, "Inventor unresolved sketch count")?;
            continue;
        }
        let mut raw_referenced_entities = Vec::new();
        for reference in sketch.entities.references() {
            if let Some(raw) = reference.index().checked_sub(1).and_then(|ordinal| {
                raw_entities
                    .get(&(sketch.identity.segment_token.as_str(), ordinal))
                    .and_then(Option::as_ref)
                    .copied()
            }) {
                if !curve::is_non_geometric(raw)
                    && !native_lines.contains(&(
                        raw.identity.segment_token.as_str(),
                        raw.identity.record_ordinal,
                    ))
                {
                    raw_referenced_entities.push(raw);
                }
            }
        }
        let mut referenced_entities = Vec::new();
        for raw in &raw_referenced_entities {
            let native = raw.id();
            if let Some(read) = read_by_native.get(native.as_str()).copied() {
                referenced_entities.push(read);
            }
        }
        let incomplete = referenced_entities.len() != raw_referenced_entities.len();
        let Some(axes) = placement_axes(sketch, &transforms, &directions) else {
            checked_inc(&mut unresolved_sketches, "Inventor unresolved sketch count")?;
            continue;
        };
        let Some(stored) = read::PlaneFrame::new(axes.origin, axes.normal, axes.u_axis) else {
            checked_inc(&mut unresolved_sketches, "Inventor unresolved sketch count")?;
            continue;
        };
        let Some(id) = sketch_id(&sketch.identity) else {
            checked_inc(&mut unresolved_sketches, "Inventor unresolved sketch count")?;
            continue;
        };
        let Ok(owner) = crate::record_identity::history_feature_id(&sketch.identity) else {
            checked_inc(&mut unresolved_sketches, "Inventor unresolved sketch count")?;
            continue;
        };
        if incomplete {
            incomplete_sketch_ids.insert(id.clone());
        }
        let mut profile_entities = referenced_entities
            .iter()
            .copied()
            .filter(|entity| !entity.construction_unread())
            .collect::<Vec<_>>();
        for &at in placed_by_sketch.get(&id).into_iter().flatten() {
            profile_entities.extend(
                block_curves[at]
                    .iter()
                    .filter(|entity| !entity.construction_unread()),
            );
        }
        let loops = build_profiles(&profile_entities);
        ctx.charge_entities(1, "project Inventor sketch")?;
        read_sketches.push(read::ReadSketch {
            id,
            owner,
            name: None,
            frame: read::frame_from_vectors(axes.origin, axes.normal, axes.u_axis),
            axes: stored,
            profiles: loops,
            native_ref: Some(sketch.id()),
        });
    }
    drop(read_by_native);
    let block_ids = block_definitions
        .iter()
        .filter_map(|(key, definition)| {
            let definition = definition.as_ref()?;
            Some((*key, sketch_id(&definition.identity)?))
        })
        .collect::<HashMap<_, _>>();
    let block_sketch_ids = block_ids.values().collect::<HashSet<_>>();
    let read_sketch_ids = read_sketches
        .iter()
        .map(|sketch| &sketch.id)
        .chain(block_ids.values())
        .collect::<HashSet<_>>();
    let previous_entity_count = read_entities.len();
    read_entities.retain(|entity| read_sketch_ids.contains(&entity.sketch));
    unresolved_entities = count_removed(
        unresolved_entities,
        previous_entity_count,
        read_entities.len(),
    )?;
    let mut read_by_key = read_entities_by_key(inventory, &read_entities);
    let links = block::linked_curves(inventory, &raw_entities, &block_curves);
    read_by_key.extend(links.iter().map(|(key, curve)| (*key, *curve)));
    let axis_lines = inventory
        .entities
        .iter()
        .filter(|entity| entity.is_axis_line())
        .map(Located::id)
        .collect::<HashSet<_>>();
    let mut relations = Vec::new();
    let mut relation_map_native = 0usize;
    let mut relation_parameter_native = 0usize;
    let mut sketch_losses = HashMap::<SketchId, SketchNativeCounts>::new();
    let mut projected_constraint_keys = HashSet::new();
    for constraint in &inventory.constraints {
        let key = (
            constraint.identity.segment_token.as_str(),
            constraint.identity.record_ordinal,
        );
        let names_link = operand_references(&constraint.kind)
            .iter()
            .filter_map(|(_, reference)| reference.record_ordinal())
            .any(|ordinal| links.contains_key(&(key.0, ordinal)));
        if (names_link || !native_constraint_keys.contains(&key))
            && raw_constraints.get(&key).and_then(Option::as_ref).is_some()
        {
            if let Some(projected) =
                project_constraint(ctx, constraint, &read_by_key, &parameter_index, &axis_lines)
                    .transpose()?
            {
                if projected.fallback.is_some()
                    && block_sketch_ids.contains(&projected.relation.sketch)
                {
                    continue;
                }
                projected_constraint_keys.insert(key);
                match projected.fallback {
                    Some(NativeFallback::Map) => {
                        checked_inc(&mut relation_map_native, "Inventor relation map count")?;
                        checked_inc(
                            &mut sketch_losses
                                .entry(projected.relation.sketch.clone())
                                .or_default()
                                .relation_map_native,
                            "Inventor sketch relation map count",
                        )?;
                    }
                    Some(NativeFallback::Parameter) => {
                        checked_inc(
                            &mut relation_parameter_native,
                            "Inventor relation parameter count",
                        )?;
                        checked_inc(
                            &mut sketch_losses
                                .entry(projected.relation.sketch.clone())
                                .or_default()
                                .relation_parameter_native,
                            "Inventor sketch relation parameter count",
                        )?;
                    }
                    None => {}
                }
                relations.push(projected.relation);
            }
        }
    }
    let mut unresolved_constraints = inventory
        .constraints
        .len()
        .checked_sub(relations.len())
        .ok_or_else(|| CodecError::malformed("Inventor constraints exceed inventory"))?;
    let projected_entity_keys = read_by_key.keys().copied().collect::<HashSet<_>>();
    let stated_blocks = block_ids
        .iter()
        .filter(|((token, ordinal), _)| {
            let Some(definition) = block_definitions
                .get(&(*token, *ordinal))
                .and_then(Option::as_ref)
            else {
                return false;
            };
            let mut seen = HashSet::new();
            definition.entities.references().iter().all(|reference| {
                reference.record_ordinal().is_some_and(|member| {
                    let key = (*token, member);
                    seen.insert(member)
                        && (projected_entity_keys.contains(&key)
                            || projected_constraint_keys.contains(&key))
                })
            })
        })
        .map(|(key, id)| (*key, id.clone()))
        .collect::<HashMap<_, _>>();
    let block_instances = block::state_instances(
        inventory,
        &placed_instances,
        &links,
        &stated_blocks,
        |key| projected_constraint_keys.contains(&key),
    );
    let raw_sketch_by_native = records_by_id(&inventory.sketches);
    let previous_sketch_count = read_sketches.len();
    let mut partial_sketches = Vec::new();
    read_sketches.retain(|read| {
        let Some(raw) = read
            .native_ref
            .as_deref()
            .and_then(|native| *raw_sketch_by_native.get(native)?)
        else {
            return false;
        };
        let mut seen = HashSet::new();
        let closed = !incomplete_sketch_ids.contains(&read.id)
            && raw.entities.references().iter().all(|reference| {
                let Some(ordinal) = reference.index().checked_sub(1) else {
                    return false;
                };
                if !seen.insert(ordinal) {
                    return false;
                }
                let key = (raw.identity.segment_token.as_str(), ordinal);
                projected_entity_keys.contains(&key)
                    || projected_constraint_keys.contains(&key)
                    || raw_entities
                        .get(&key)
                        .and_then(Option::as_ref)
                        .is_some_and(|source| curve::is_non_geometric(source))
                    || native_lines.contains(&key)
                    || native_constraint_keys.contains(&key)
                    || circle_parameter_keys.contains(&key)
                    || text_keys.contains(&key)
            });
        if !closed {
            let mut partial = read.clone();
            partial.profiles.clear();
            partial_sketches.push(partial);
        }
        closed
    });
    unresolved_sketches = count_removed(
        unresolved_sketches,
        previous_sketch_count,
        read_sketches.len(),
    )?;
    let closed_sketch_ids = read_sketches
        .iter()
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let kept_sketch_ids = closed_sketch_ids
        .iter()
        .copied()
        .chain(stated_blocks.values())
        .collect::<HashSet<_>>();
    let partial_ids = partial_sketches
        .iter()
        .map(|sketch| &sketch.id)
        .collect::<HashSet<_>>();
    let open_entities = read_entities
        .iter()
        .filter(|entity| partial_ids.contains(&entity.sketch))
        .cloned()
        .collect::<Vec<_>>();
    let previous_entity_count = read_entities.len();
    read_entities.retain(|entity| kept_sketch_ids.contains(&entity.sketch));
    unresolved_entities = count_removed(
        unresolved_entities,
        previous_entity_count,
        read_entities.len(),
    )?;
    read_entities.extend(
        block_curves
            .into_iter()
            .flatten()
            .filter(|curve| closed_sketch_ids.contains(&curve.sketch)),
    );
    let raw_constraint_by_native = records_by_id(&inventory.constraints);
    let mut members_by_id = HashMap::new();
    for (sketch, ordinals) in inventory.sketches.iter().zip(&members) {
        if let Some(id) = sketch_id(&sketch.identity) {
            members_by_id.insert(id, ordinals);
        }
    }
    for (definition, ordinals) in inventory.block_definitions.iter().zip(&block_members) {
        if let Some(id) = sketch_id(&definition.identity) {
            members_by_id.insert(id, ordinals);
        }
    }
    let previous_constraint_count = relations.len();
    relations.retain(|constraint| {
        if !kept_sketch_ids.contains(&constraint.sketch) {
            return false;
        }
        let Some(raw_constraint) = raw_constraint_by_native
            .get(constraint.native_ref.as_str())
            .copied()
            .flatten()
        else {
            return false;
        };
        members_by_id
            .get(&constraint.sketch)
            .is_some_and(|ordinals| ordinals.contains(&raw_constraint.identity.record_ordinal))
    });
    unresolved_constraints = count_removed(
        unresolved_constraints,
        previous_constraint_count,
        relations.len(),
    )?;
    let closed_sketch_keys = read_sketches
        .iter()
        .filter_map(|sketch| {
            let raw = (*raw_sketch_by_native.get(sketch.native_ref.as_deref()?)?)?;
            Some((
                raw.identity.segment_token.as_str(),
                raw.identity.record_ordinal,
            ))
        })
        .collect::<HashSet<_>>();
    let admitted_entities = inventory
        .entities
        .iter()
        .filter(|entity| {
            let token = entity.identity.segment_token.as_str();
            let ordinal = entity.identity.record_ordinal;
            polygons.entities.contains(&(token, ordinal))
                && polygon::listed_on_closed_sketch(inventory, &closed_sketch_keys, token, ordinal)
        })
        .count();
    unresolved_entities = release_admitted(unresolved_entities, admitted_entities)?;
    let admitted_point_relations = inventory
        .constraints
        .iter()
        .filter(|constraint| {
            let token = constraint.identity.segment_token.as_str();
            let ordinal = constraint.identity.record_ordinal;
            polygons.point_relations.contains(&(token, ordinal))
                && polygon::listed_on_closed_sketch(inventory, &closed_sketch_keys, token, ordinal)
        })
        .count();
    unresolved_constraints = release_admitted(unresolved_constraints, admitted_point_relations)?;
    let native_spline_points =
        count_off_curve_spline_points(&relations, &raw_constraint_by_native, &read_entities)?;
    let (paired, unprojected_paired) = project_paired_points(
        ctx,
        inventory,
        &raw_entities,
        &raw_sketches,
        &read_entities,
        &mut sketch_losses,
    )?;
    relations.extend(paired);
    let mut stated_records = HashSet::new();
    let block_instances = block_instances
        .into_iter()
        .filter(|instance| closed_sketch_ids.contains(&instance.sketch))
        .collect::<Vec<_>>();
    for instance in &block_instances {
        let entity_count = 1_usize
            .checked_add(instance.links.len())
            .ok_or_else(|| CodecError::malformed("Inventor block instance link count overflows"))?;
        unresolved_entities = release_admitted(unresolved_entities, entity_count)?;
        unresolved_constraints = release_admitted(unresolved_constraints, 1)?;
        stated_records.insert(instance.native_ref.clone());
        stated_records.extend(instance.links.iter().cloned());
    }
    let stated_patterns = {
        let read_by_key = read_entities_by_key(inventory, &read_entities);
        pattern::transfer(
            inventory,
            &raw_entities,
            &read_by_key,
            |token, reference| {
                let native = parameter_native_id(token, reference)?;
                let id = parameter_index.get(&native)?;
                Some((id.clone(), *parameter_numbers.get(id)?))
            },
        )
    };
    for stated in stated_patterns {
        let anchor = &stated.anchor.identity;
        let Ok(id) = SketchConstraintId::mint(format!(
            "inventor:design:sketch-constraint#{}-{}",
            anchor.segment_token, anchor.record_ordinal
        )) else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor sketch pattern")?;
        unresolved_entities = release_admitted(unresolved_entities, 1)?;
        unresolved_constraints = release_admitted(unresolved_constraints, stated.relations.len())?;
        stated_records.insert(stated.anchor.id());
        relations.push(read::PendingConstraint {
            decision: read::RelationDecision::Typed(stated.relation),
            orientation: None,
            id,
            sketch: stated.sketch,
            native_ref: stated.anchor.id(),
        });
    }
    let mut native_carrier_conflicts = 0_usize;
    for sketch in &carrier_conflicts {
        if closed_sketch_ids.contains(sketch) {
            checked_inc(
                &mut native_carrier_conflicts,
                "Inventor carrier conflict count",
            )?;
            checked_inc(
                &mut sketch_losses
                    .entry((*sketch).clone())
                    .or_default()
                    .carrier_conflicts,
                "Inventor sketch carrier conflict count",
            )?;
        }
    }
    let mut native_degenerate_lines = 0_usize;
    for sketch in &degenerate {
        if closed_sketch_ids.contains(sketch) {
            checked_inc(
                &mut native_degenerate_lines,
                "Inventor degenerate line count",
            )?;
            checked_inc(
                &mut sketch_losses
                    .entry((*sketch).clone())
                    .or_default()
                    .degenerate_lines,
                "Inventor sketch degenerate line count",
            )?;
        }
    }
    let mut native_rounded_lines = 0_usize;
    for sketch in &rounded {
        if closed_sketch_ids.contains(sketch) {
            checked_inc(&mut native_rounded_lines, "Inventor rounded line count")?;
            checked_inc(
                &mut sketch_losses
                    .entry((*sketch).clone())
                    .or_default()
                    .rounded_lines,
                "Inventor sketch rounded line count",
            )?;
        }
    }
    let unresolved_construction = read_entities
        .iter()
        .filter(|entity| closed_sketch_ids.contains(&entity.sketch) && entity.construction_unread())
        .count();
    let raw_by_id = records_by_id(&inventory.entities);
    let read_by_id = read_entities
        .iter()
        .map(|entity| (&entity.id, entity))
        .collect::<HashMap<_, _>>();
    let mut read_constraints = relations
        .iter()
        .map(|pending| {
            let mut read = read::design_constraint(
                pending,
                &read_entities,
                &parameter_kinds,
                &parameter_numbers,
            );
            read.center = read.center.filter(|binding| {
                names_stored_center(
                    binding,
                    &pending.sketch,
                    &read_by_id,
                    &raw_by_id,
                    &raw_entities,
                )
            });
            read
        })
        .collect::<Vec<_>>();
    let mut block_entities = HashMap::<_, Vec<_>>::new();
    let mut block_constraints = HashMap::<_, Vec<_>>::new();
    if !stated_blocks.is_empty() {
        let stated = stated_blocks.values().collect::<HashSet<_>>();
        let (inside, outside) = read_entities
            .into_iter()
            .partition::<Vec<_>, _>(|entity| stated.contains(&entity.sketch));
        read_entities = outside;
        for entity in inside {
            block_entities
                .entry(entity.sketch.clone())
                .or_default()
                .push(entity);
        }
        let (inside, outside) = read_constraints.into_iter().partition::<Vec<_>, _>(
            |constraint: &read::ReadConstraint| stated.contains(&constraint.design.sketch),
        );
        read_constraints = outside;
        for constraint in inside {
            block_constraints
                .entry(constraint.design.sketch.clone())
                .or_default()
                .push(constraint);
        }
    }
    let mut blocks = Vec::new();
    for (key, id) in stated_blocks {
        let Some(definition) = block_definitions.get(&key).and_then(Option::as_ref) else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor sketch block")?;
        blocks.push(read::ReadBlock {
            entities: block_entities.remove(&id).unwrap_or_default(),
            constraints: block_constraints.remove(&id).unwrap_or_default(),
            owner: crate::record_identity::history_feature_id(&definition.identity)?,
            record: definition.identity.clone(),
            name: None,
            folder: None,
            native_ref: definition.id(),
            id,
        });
    }
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    let (texts, projected_text_members) =
        text::resolve_texts(inventory, &read_sketches, &read_entities);
    Ok(SketchProjection {
        reads: read::SketchReads {
            sketches: read_sketches,
            partial_sketches,
            entities: read_entities,
            open_entities,
            constraints: read_constraints,
            projected_edges,
            blocks,
            block_instances,
            texts,
            projected_text_members,
        },
        unresolved_sketches,
        unresolved_entities,
        unresolved_constraints,
        unresolved_construction,
        unresolved_projection_sources,
        native_carrier_conflicts,
        native_degenerate_lines,
        native_rounded_lines,
        assembly_face_sketches: 0,
        assembly_face_entities: 0,
        assembly_face_constraints: 0,
        unprojected_paired,
        relation_map_native,
        relation_parameter_native,
        native_spline_points,
        stated_records,
        sketch_losses,
    })
}

fn read_entities_by_key<'a>(
    inventory: &'a SketchInventory,
    read_entities: &'a [read::ReadEntity],
) -> HashMap<(&'a str, u32), &'a read::ReadEntity> {
    let by_native = read_entities
        .iter()
        .filter_map(|entity| Some((entity.native_ref.as_deref()?, entity)))
        .collect::<HashMap<_, _>>();
    inventory
        .entities
        .iter()
        .filter_map(|raw| {
            let read = *by_native.get(raw.id().as_str())?;
            let identity = &raw.identity;
            Some((
                (identity.segment_token.as_str(), identity.record_ordinal),
                read,
            ))
        })
        .collect()
}

pub(crate) fn exclude_face_placed(
    projection: &mut SketchProjection,
    inventory: &SketchInventory,
    face_placements: &[FacePlacement],
) -> Result<(), CodecError> {
    let mut face_transforms: HashSet<(&str, u32)> = HashSet::new();
    for placement in face_placements {
        let Some(ordinal) = placement.transform.index().checked_sub(1) else {
            continue;
        };
        face_transforms.insert((placement.identity.segment_token.as_str(), ordinal));
    }
    if face_transforms.is_empty() {
        return Ok(());
    }
    let mut face_records: HashSet<String> = HashSet::new();
    for sketch in &inventory.sketches {
        let token = sketch.identity.segment_token.as_str();
        let Some(transform) = sketch.transform.index().checked_sub(1) else {
            continue;
        };
        if face_transforms.contains(&(token, transform)) {
            face_records.insert(sketch.id());
        }
    }
    if face_records.is_empty() {
        return Ok(());
    }
    let reads = &mut projection.reads;
    let face_ids: HashSet<SketchId> = reads
        .sketches
        .iter()
        .chain(&reads.partial_sketches)
        .filter(|sketch| {
            sketch
                .native_ref
                .as_deref()
                .is_some_and(|native| face_records.contains(native))
        })
        .map(|sketch| sketch.id.clone())
        .collect();
    if face_ids.is_empty() {
        return Ok(());
    }
    let closed_before = reads.sketches.len();
    let partial_before = reads.partial_sketches.len();
    let face_closed_ids: HashSet<SketchId> = reads
        .sketches
        .iter()
        .filter(|sketch| face_ids.contains(&sketch.id))
        .map(|sketch| sketch.id.clone())
        .collect();
    reads
        .sketches
        .retain(|sketch| !face_ids.contains(&sketch.id));
    reads
        .partial_sketches
        .retain(|sketch| !face_ids.contains(&sketch.id));
    let removed_partial = partial_before
        .checked_sub(reads.partial_sketches.len())
        .ok_or_else(|| CodecError::malformed("Inventor partial sketch count grew"))?;
    let face_sketches = closed_before
        .checked_sub(reads.sketches.len())
        .and_then(|removed| removed.checked_add(removed_partial))
        .ok_or_else(|| CodecError::malformed("Inventor face sketch count overflows"))?;
    reads
        .open_entities
        .retain(|entity| !face_ids.contains(&entity.sketch));
    reads
        .block_instances
        .retain(|instance| !face_ids.contains(&instance.sketch));
    let removed_construction = reads
        .entities
        .iter()
        .filter(|entity| face_closed_ids.contains(&entity.sketch) && entity.construction_unread())
        .count();
    let removed_entities: HashSet<String> = reads
        .entities
        .iter()
        .filter(|entity| face_ids.contains(&entity.sketch))
        .filter_map(|entity| entity.native_ref.clone())
        .collect();
    let resolved: HashSet<&str> = reads
        .projected_edges
        .iter()
        .map(|(native, _)| native.as_str())
        .collect();
    let linked: HashSet<(&str, u32)> = inventory
        .projection_links
        .iter()
        .filter_map(|link| {
            Some((
                link.identity.segment_token.as_str(),
                link.curve.index().checked_sub(1)?,
            ))
        })
        .collect();
    let give_back = inventory
        .entities
        .iter()
        .filter(|entity| {
            let native = entity.id();
            removed_entities.contains(&native)
                && !resolved.contains(native.as_str())
                && linked.contains(&(
                    entity.identity.segment_token.as_str(),
                    entity.identity.record_ordinal,
                ))
        })
        .count();
    let face_off_curve = {
        let entity_by_native = reads
            .entities
            .iter()
            .filter_map(|entity| entity.native_ref.as_deref().map(|native| (native, entity)))
            .collect::<HashMap<_, _>>();
        let raw_constraint_by_native = records_by_id(&inventory.constraints);
        reads
            .constraints
            .iter()
            .filter(|constraint| face_ids.contains(&constraint.design.sketch))
            .filter(|constraint| {
                constraint
                    .design
                    .native_ref
                    .as_ref()
                    .and_then(|native| *raw_constraint_by_native.get(native.as_str())?)
                    .is_some_and(|raw| spline_point_misses_curve(raw, &entity_by_native))
            })
            .count()
    };
    let face_sketch_keys: HashSet<(&str, u32)> = inventory
        .sketches
        .iter()
        .filter(|sketch| face_records.contains(&sketch.id()))
        .map(|sketch| {
            (
                sketch.identity.segment_token.as_str(),
                sketch.identity.record_ordinal,
            )
        })
        .collect();
    let face_entity_records = inventory
        .entities
        .iter()
        .filter(|entity| {
            entity.sketch.record_ordinal().is_some_and(|ordinal| {
                face_sketch_keys.contains(&(entity.identity.segment_token.as_str(), ordinal))
            })
        })
        .map(Located::id)
        .collect::<HashSet<_>>();
    projection
        .stated_records
        .retain(|record| !face_entity_records.contains(record));
    let entities_before = reads.entities.len();
    reads
        .entities
        .retain(|entity| !face_ids.contains(&entity.sketch));
    let face_entities = entities_before
        .checked_sub(reads.entities.len())
        .ok_or_else(|| CodecError::malformed("Inventor entity count grew"))?;
    let constraints_before = reads.constraints.len();
    reads
        .constraints
        .retain(|constraint| !face_ids.contains(&constraint.design.sketch));
    let face_constraints = constraints_before
        .checked_sub(reads.constraints.len())
        .ok_or_else(|| CodecError::malformed("Inventor constraint count grew"))?;
    reads
        .projected_edges
        .retain(|(native, _)| !removed_entities.contains(native));
    let sub_excluded = |count: &mut usize, removed: usize| -> Result<(), CodecError> {
        *count = count
            .checked_sub(removed)
            .ok_or_else(|| CodecError::malformed("Inventor excluded count exceeds prior count"))?;
        Ok(())
    };
    sub_excluded(&mut projection.unresolved_sketches, removed_partial)?;
    sub_excluded(
        &mut projection.unresolved_construction,
        removed_construction,
    )?;
    for id in &face_ids {
        if let Some(removed) = projection.sketch_losses.remove(id) {
            sub_excluded(
                &mut projection.native_carrier_conflicts,
                removed.carrier_conflicts,
            )?;
            sub_excluded(
                &mut projection.native_degenerate_lines,
                removed.degenerate_lines,
            )?;
            sub_excluded(&mut projection.native_rounded_lines, removed.rounded_lines)?;
            sub_excluded(
                &mut projection.relation_map_native,
                removed.relation_map_native,
            )?;
            sub_excluded(
                &mut projection.relation_parameter_native,
                removed.relation_parameter_native,
            )?;
            sub_excluded(
                &mut projection.unprojected_paired,
                removed.unprojected_paired,
            )?;
        }
    }
    sub_excluded(&mut projection.unresolved_projection_sources, give_back)?;
    projection.assembly_face_sketches = projection
        .assembly_face_sketches
        .checked_add(face_sketches)
        .ok_or_else(|| CodecError::malformed("Inventor assembly face sketch count overflows"))?;
    projection.assembly_face_entities = projection
        .assembly_face_entities
        .checked_add(face_entities)
        .ok_or_else(|| CodecError::malformed("Inventor assembly face entity count overflows"))?;
    projection.assembly_face_constraints = projection
        .assembly_face_constraints
        .checked_add(face_constraints)
        .ok_or_else(|| {
            CodecError::malformed("Inventor assembly face constraint count overflows")
        })?;
    projection.native_spline_points = projection
        .native_spline_points
        .checked_sub(face_off_curve)
        .ok_or_else(|| CodecError::malformed("Inventor spline-point count exceeds prior count"))?;
    Ok(())
}

fn project_paired_points(
    ctx: &DecodeContext<'_>,
    inventory: &SketchInventory,
    raw_entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    raw_sketches: &HashMap<(&str, u32), Option<&PmDcSketch>>,
    read_entities: &[read::ReadEntity],
    sketch_losses: &mut HashMap<SketchId, SketchNativeCounts>,
) -> Result<(Vec<read::PendingConstraint>, usize), CodecError> {
    let by_id = read_entities
        .iter()
        .map(|entity| (entity.id.clone(), entity))
        .collect::<HashMap<_, _>>();
    let mut pending = Vec::new();
    let mut unprojected = 0usize;
    for record in &inventory.entities {
        let PmDcSketchEntityKind::Point {
            position,
            tail: PointTail::Paired(paired),
            ..
        } = &record.kind
        else {
            continue;
        };
        if !emit_paired_point(
            ctx,
            record,
            *position,
            paired,
            raw_entities,
            &by_id,
            &mut pending,
        )? {
            checked_inc(&mut unprojected, "Inventor unprojected paired point count")?;
            if let Some(id) = record
                .sketch
                .record_ordinal()
                .and_then(|ordinal| {
                    raw_sketches
                        .get(&(record.identity.segment_token.as_str(), ordinal))
                        .and_then(Option::as_ref)
                })
                .and_then(|sketch| sketch_id(&sketch.identity))
            {
                checked_inc(
                    &mut sketch_losses.entry(id).or_default().unprojected_paired,
                    "Inventor sketch unprojected paired point count",
                )?;
            }
        }
    }
    Ok((pending, unprojected))
}

fn emit_paired_point(
    ctx: &DecodeContext<'_>,
    record: &PmDcSketchEntity,
    position: [FiniteReal; 2],
    paired: &PointPairedAssociation,
    raw_entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    by_id: &HashMap<SketchEntityId, &read::ReadEntity>,
    pending: &mut Vec<read::PendingConstraint>,
) -> Result<bool, CodecError> {
    let Some(point_id) = entity_id(record) else {
        return Ok(false);
    };
    let Some(point) = by_id.get(&point_id) else {
        return Ok(false);
    };
    if !matches!(point.curve.planar, Some(PlanarCurve::Point(_))) {
        return Ok(false);
    }
    let token = record.identity.segment_token.as_str();
    let mut curves = [None, None];
    for (slot, reference) in paired.operands().iter().enumerate() {
        let Some(ordinal) = reference.record_ordinal() else {
            return Ok(false);
        };
        let Some(raw) = raw_entities.get(&(token, ordinal)).and_then(|found| *found) else {
            return Ok(false);
        };
        let Some(id) = entity_id(raw) else {
            return Ok(false);
        };
        let Some(read) = by_id.get(&id) else {
            return Ok(false);
        };
        if read.sketch != point.sketch || read.id == point.id {
            return Ok(false);
        }
        let Some(curve) = read.curve.planar.as_ref() else {
            return Ok(false);
        };
        if !projected_paired_curve(&raw.kind, curve) {
            return Ok(false);
        }
        curves[slot] = Some((raw, *read));
    }
    let [Some((left, left_read)), Some((right, right_read))] = curves else {
        return Ok(false);
    };
    if left_read.id == right_read.id {
        return Ok(false);
    }
    let at = |reference: PmDcReference| resolve_point(token, reference.index(), raw_entities);
    if !point_tail::on_line_or_circle_pair(position, [&left.kind, &right.kind], at) {
        return Ok(false);
    }
    let mut ids = Vec::new();
    for slot in 0..2 {
        let Some(id) = SketchConstraintId::mint(format!(
            "inventor:design:sketch-constraint#{}-{}-paired-{slot}",
            record.identity.segment_token, record.identity.record_ordinal
        ))
        .ok() else {
            return Ok(false);
        };
        ids.push(id);
    }
    ctx.charge_entities(2, "project Inventor sketch constraint")?;
    for (id, curve) in ids.into_iter().zip([left_read, right_read]) {
        pending.push(read::PendingConstraint {
            decision: read::RelationDecision::Typed(SketchRelation::Coincident {
                a: Operand::Entity(point_id.clone()),
                b: Operand::Entity(curve.id.clone()),
            }),
            orientation: None,
            id,
            sketch: point.sketch.clone(),
            native_ref: record.id(),
        });
    }
    Ok(true)
}

fn projected_paired_curve(kind: &PmDcSketchEntityKind, curve: &PlanarCurve) -> bool {
    matches!(
        (kind, curve),
        (PmDcSketchEntityKind::Line { .. }, PlanarCurve::Line { .. })
            | (
                PmDcSketchEntityKind::Circle { .. },
                PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. },
            )
    )
}

pub(crate) fn carrier_conflict_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::SketchConstructionCarrierConflict.counted(count, |count| format!(
            "Retained {count} Inventor construction line(s) natively: the stored carrier and the endpoint positions disagree, and neither is applied. Construction lines bound no profile."
        ))
}

pub(crate) fn degenerate_line_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::SketchDegenerateLineNative.counted(count, |count| format!(
            "Retained {count} Inventor line(s) natively: the endpoints share one position, so the record stores no segment, and a zero-length line bounds no profile."
        ))
}

pub(crate) fn rounded_line_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::SketchLineEndpointsRoundingAssumed.counted(count, |count| format!(
            "{count} Inventor line(s) have distinct stored endpoints within rounding; the reader assumes that the difference is rounding and reads one position."
        ))
}

pub(crate) fn graph_loss(
    sketches: usize,
    entities: usize,
    constraints: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::InventorLossCode::SketchGraphOpen.counted(sketches, |sketches| format!(
            "Retained {sketches} Inventor sketch record(s), {entities} sketch-entity record(s), and {constraints} sketch-constraint record(s) whose neutral graph is not closed."
        ))
}

pub(crate) fn polygon_control_vertex_loss(
    constraints: &[PmDcSketchConstraint],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let count = constraints
        .iter()
        .filter(|constraint| {
            matches!(
                constraint.kind,
                PmDcSketchConstraintKind::PolygonControl { vertex, .. } if vertex[0] != vertex[1]
            )
        })
        .count();
    crate::loss::InventorLossCode::SketchPolygonControlVerticesDiffer.counted(count, |count| format!(
            "Retained {count} Inventor polygon control relation(s) with two different vertex references natively: the reading that the relation repeats one vertex reference is not proven and is not applied."
        ))
}

fn measures_axis_line(members: &[&read::ReadEntity], axis_lines: &HashSet<String>) -> bool {
    members.iter().any(|member| {
        member
            .native_ref
            .as_deref()
            .is_some_and(|native| axis_lines.contains(native))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeFallback {
    Map,
    Parameter,
}

fn operand_references(kind: &PmDcSketchConstraintKind) -> Vec<(&'static str, PmDcReference)> {
    use PmDcSketchConstraintKind as Kind;
    match kind {
        Kind::SplinePoint { spline, point } => vec![("spline", *spline), ("point", *point)],
        Kind::Coincident { first, second }
        | Kind::Parallel { first, second, .. }
        | Kind::Perpendicular { first, second, .. }
        | Kind::Tangent { first, second, .. }
        | Kind::HorizontalDistance { first, second, .. }
        | Kind::VerticalDistance { first, second, .. }
        | Kind::EqualRadius { first, second }
        | Kind::EqualLength { first, second }
        | Kind::Distance { first, second, .. }
        | Kind::Angle { first, second, .. }
        | Kind::HorizontalAlignment { first, second }
        | Kind::VerticalAlignment { first, second }
        | Kind::PolygonRelation { first, second, .. }
        | Kind::Collinear { first, second, .. } => vec![("first", *first), ("second", *second)],
        Kind::Horizontal { entity, .. }
        | Kind::Vertical { entity, .. }
        | Kind::Radius { entity, .. }
        | Kind::Diameter { entity, .. }
        | Kind::CircleParameter { entity, .. }
        | Kind::Fix { entity } => vec![("entity", *entity)],
        Kind::CircleCenter { entity, center } => vec![("entity", *entity), ("center", *center)],
        Kind::Midpoint { entity, point, .. } => vec![("entity", *entity), ("point", *point)],
        Kind::Symmetric {
            first,
            second,
            axis,
        } => vec![("first", *first), ("second", *second), ("axis", *axis)],
        Kind::EqualDistance { first, second } => vec![
            ("first", first[0]),
            ("first", first[1]),
            ("second", second[0]),
            ("second", second[1]),
        ],
        Kind::PolygonControl { .. } | Kind::BlockGroup { .. } => Vec::new(),
    }
}

fn native_kind_name(kind: &PmDcSketchConstraintKind) -> &'static str {
    use PmDcSketchConstraintKind as Kind;
    match kind {
        Kind::SplinePoint { .. } => "spline_point",
        Kind::Coincident { .. } => "coincident",
        Kind::Parallel { .. } => "parallel",
        Kind::Perpendicular { .. } => "perpendicular",
        Kind::Tangent { .. } => "tangent",
        Kind::Horizontal { .. } => "horizontal",
        Kind::Vertical { .. } => "vertical",
        Kind::HorizontalDistance { .. } => "horizontal_distance_dimension",
        Kind::VerticalDistance { .. } => "vertical_distance_dimension",
        Kind::Radius { .. } => "radius",
        Kind::Diameter { .. } => "diameter",
        Kind::CircleParameter { .. } => "circle_parameter",
        Kind::CircleCenter { .. } => read::CIRCLE_CENTER_KIND,
        Kind::EqualRadius { .. } => "equal_radius",
        Kind::EqualLength { .. } => "equal_length",
        Kind::Distance { .. } => "distance",
        Kind::Angle { .. } => "angle_dimension",
        Kind::Midpoint { .. } => "midpoint",
        Kind::Fix { .. } => "fix",
        Kind::HorizontalAlignment { .. } => "horizontal_alignment",
        Kind::VerticalAlignment { .. } => "vertical_alignment",
        Kind::Collinear { .. } => "collinear",
        Kind::Symmetric { .. } => "symmetric",
        Kind::PolygonRelation { .. } => "polygon_relation",
        Kind::BlockGroup { .. } => "block_group",
        Kind::PolygonControl { .. } => "polygon_control",
        Kind::EqualDistance { .. } => "equal_distance",
    }
}

fn relation_orientation(kind: &PmDcSketchConstraintKind) -> Option<u32> {
    use PmDcSketchConstraintKind as Kind;
    match kind {
        Kind::Parallel { orientation, .. } | Kind::Perpendicular { orientation, .. } => {
            Some(u32::from(*orientation))
        }
        Kind::Tangent { extension, .. } => *extension,
        Kind::Horizontal { state, .. } | Kind::Vertical { state, .. } => Some(u32::from(*state)),
        Kind::Collinear { state, .. } => Some(u32::from(*state)),
        _ => None,
    }
}

fn dimension_parameter(constraint: &PmDcSketchConstraint) -> Option<PmDcReference> {
    use PmDcSketchConstraintKind as Kind;
    match &constraint.kind {
        Kind::Radius { .. }
        | Kind::Diameter { .. }
        | Kind::Distance { .. }
        | Kind::Angle { .. } => constraint.header.parameter,
        Kind::HorizontalDistance { parameter, .. } | Kind::VerticalDistance { parameter, .. } => {
            Some(*parameter)
        }
        _ => None,
    }
}

fn dimension_parameter_unresolved(
    constraint: &PmDcSketchConstraint,
    parameters: &HashMap<String, ParameterId>,
) -> bool {
    use PmDcSketchConstraintKind as Kind;
    if !matches!(
        constraint.kind,
        Kind::Radius { .. }
            | Kind::Diameter { .. }
            | Kind::Distance { .. }
            | Kind::Angle { .. }
            | Kind::HorizontalDistance { .. }
            | Kind::VerticalDistance { .. }
    ) {
        return false;
    }
    match dimension_parameter(constraint) {
        Some(reference) => resolve_parameter(constraint, reference, parameters).is_none(),
        None => true,
    }
}

struct BuiltConstraint {
    relation: read::PendingConstraint,
    fallback: Option<NativeFallback>,
}

pub(crate) fn constraint_maps_supported(constraint: &PmDcSketchConstraint) -> bool {
    (constraint.header.scalar_map.metadata().is_none()
        && constraint.header.scalar_map.entries().is_empty()
        && constraint.header.reference_map.metadata().is_none()
        && constraint.header.reference_map.entries().is_empty())
        || solver_hint(constraint)
}

fn count_off_curve_spline_points(
    relations: &[read::PendingConstraint],
    raw_by_native: &HashMap<String, Option<&PmDcSketchConstraint>>,
    entities: &[read::ReadEntity],
) -> Result<usize, CodecError> {
    let by_native = entities
        .iter()
        .filter_map(|entity| entity.native_ref.as_deref().map(|native| (native, entity)))
        .collect::<HashMap<_, _>>();
    let mut count = 0usize;
    for relation in relations {
        let Some(Some(raw)) = raw_by_native.get(relation.native_ref.as_str()) else {
            continue;
        };
        if !spline_point_misses_curve(raw, &by_native) {
            continue;
        }
        count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor spline-point count overflows"))?;
    }
    Ok(count)
}

fn spline_point_misses_curve(
    constraint: &PmDcSketchConstraint,
    by_native: &HashMap<&str, &read::ReadEntity>,
) -> bool {
    let PmDcSketchConstraintKind::SplinePoint { spline, point } = constraint.kind else {
        return false;
    };
    let Some(spline_entity) = read_entity_named(constraint, spline, by_native) else {
        return false;
    };
    let Some(point_entity) = read_entity_named(constraint, point, by_native) else {
        return false;
    };
    !point_on_resolved_spline(spline_entity, point_entity)
}

fn read_entity_named<'a>(
    constraint: &PmDcSketchConstraint,
    reference: PmDcReference,
    by_native: &HashMap<&str, &'a read::ReadEntity>,
) -> Option<&'a read::ReadEntity> {
    let ordinal = reference.index().checked_sub(1)?;
    let native = record_id("sketch-entity", &constraint.identity.segment_token, ordinal);
    by_native.get(native.as_str()).copied()
}

/// Whether the point operand lies on the spline operand's resolved curve. Any
/// other pair stays a native spline-point relation.
fn point_on_resolved_spline(spline: &read::ReadEntity, point: &read::ReadEntity) -> bool {
    let Some(PlanarCurve::Nurbs(curve)) = &spline.curve.planar else {
        return false;
    };
    let Some(PlanarCurve::Point(position)) = &point.curve.planar else {
        return false;
    };
    curve.passes_through(position.get(), spline::EPS_SPLINE_POINT_ON_CURVE_MM)
}

struct Members<'a>(Vec<&'a read::ReadEntity>);

impl SketchPlaces<Planar> for Members<'_> {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, _: &SketchEntityId, _: CurvePoint) -> Option<Operand<Planar>> {
        None
    }

    fn position(&mut self, (entity, _): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        let member = self.0.iter().find(|member| &member.id == entity)?;
        match &member.curve.planar {
            Some(PlanarCurve::Point(point)) => Some([point.get().u, point.get().v]),
            _ => None,
        }
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        let member = self.0.iter().find(|member| &member.id == entity)?;
        member.class()
    }

    fn bounded(&self, entity: &SketchEntityId) -> Option<bool> {
        let member = self.0.iter().find(|member| &member.id == entity)?;
        member.curve.planar.as_ref().map(PlanarCurve::is_bounded)
    }
}

fn circular_center(entity: &read::ReadEntity) -> Option<Point2> {
    match &entity.curve.planar {
        Some(PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. }) => {
            Some(center.get())
        }
        _ => None,
    }
}

fn centers_coincide(first: &read::ReadEntity, second: &read::ReadEntity) -> bool {
    let (Some(a), Some(b)) = (circular_center(first), circular_center(second)) else {
        return false;
    };
    (a.u - b.u).hypot(a.v - b.v) <= EPS_SKETCH_ARC_END_ON_CIRCLE_CM * MM_PER_CM
}

fn stated_relation<'a>(
    constraint: &PmDcSketchConstraint,
    members: &[&'a read::ReadEntity],
    axis_lines: &HashSet<String>,
) -> StatedRelation<'a, Planar> {
    use PmDcSketchConstraintKind as Kind;
    use StatedRelation as Stated;
    let places = members
        .iter()
        .map(|member| (&member.id, None))
        .collect::<Vec<_>>();
    let all = |class| members.iter().all(|member| member.class() == Some(class));
    let distance = |between, along, doubled| Stated::Distance {
        between,
        along,
        doubled,
        signed: false,
    };
    match (&constraint.kind, places.as_slice()) {
        (Kind::SplinePoint { .. }, _) if point_on_resolved_spline(members[0], members[1]) => {
            Stated::Coincident(places)
        }
        (Kind::Coincident { .. }, _) => Stated::Coincident(places),
        (Kind::Parallel { .. }, &[a, b]) => Stated::Parallel([a, b]),
        (Kind::Perpendicular { .. }, &[a, b]) => Stated::Perpendicular([a, b]),
        (Kind::Tangent { .. }, &[a, b]) => Stated::Tangent([a, b]),
        (Kind::Horizontal { .. }, &[line]) => Stated::Horizontal(line, None),
        (Kind::Vertical { .. }, &[line]) => Stated::Vertical(line, None),
        (Kind::HorizontalAlignment { .. }, &[a, b]) => Stated::Horizontal(a, Some(b)),
        (Kind::VerticalAlignment { .. }, &[a, b]) => Stated::Vertical(a, Some(b)),
        (Kind::HorizontalDistance { .. }, &[a, b]) => {
            distance([a, b], DistanceAxis::Horizontal, false)
        }
        (Kind::VerticalDistance { .. }, &[a, b]) => distance([a, b], DistanceAxis::Vertical, false),
        (Kind::Distance { .. }, &[a, b]) => distance(
            [a, b],
            DistanceAxis::Aligned,
            measures_axis_line(members, axis_lines),
        ),
        (Kind::Radius { .. }, &[(of, _)]) => Stated::Radial {
            of: vec![of],
            measure: RadialMeasure::Radius,
        },
        (Kind::Diameter { .. }, &[(of, _)]) => Stated::Radial {
            of: vec![of],
            measure: RadialMeasure::Diameter,
        },
        (Kind::EqualRadius { .. }, &[a, b]) if all(EntityClass::Circle) => Stated::Equal([a, b]),
        (Kind::CircleCenter { .. }, &[a, b])
            if all(EntityClass::Circle) && centers_coincide(members[0], members[1]) =>
        {
            Stated::Concentric([a, b])
        }
        (Kind::EqualLength { .. } | Kind::PolygonRelation { .. }, &[a, b])
            if all(EntityClass::Line) =>
        {
            Stated::Equal([a, b])
        }
        (Kind::Midpoint { .. }, &[(of, _), point])
            if curve::midpoint_supported(constraint, members[0].curve.planar.as_ref()) =>
        {
            Stated::Midpoint { point, of }
        }
        (Kind::Fix { .. }, &[place]) => Stated::Fixed(place),
        (Kind::Collinear { .. }, &[a, b]) => Stated::Collinear([a, b]),
        (Kind::EqualDistance { .. }, &[a, b, c, d]) => Stated::EqualDistance([[a, b], [c, d]]),
        (Kind::Symmetric { .. }, &[a, b, about]) => Stated::Symmetric {
            members: [a, b],
            about,
        },
        _ => Stated::Other(places),
    }
}

fn project_constraint(
    ctx: &DecodeContext<'_>,
    constraint: &PmDcSketchConstraint,
    entities: &HashMap<(&str, u32), &read::ReadEntity>,
    parameters: &HashMap<String, ParameterId>,
    axis_lines: &HashSet<String>,
) -> Option<Result<BuiltConstraint, CodecError>> {
    use PmDcSketchConstraintKind as Kind;
    let references = operand_references(&constraint.kind);
    let token = constraint.identity.segment_token.as_str();
    let members = references
        .iter()
        .map(|(_, reference)| {
            let ordinal = reference.index().checked_sub(1)?;
            entities.get(&(token, ordinal)).copied()
        })
        .collect::<Option<Vec<_>>>()?;
    let sketch = members.first()?.sketch.clone();
    if members.iter().any(|member| member.sketch != sketch) {
        return None;
    }
    let maps_supported = constraint_maps_supported(constraint)
        || match coincident_spline_hint(ctx, constraint, &members) {
            Ok(hinted) => hinted,
            Err(limit) => return Some(Err(limit.into())),
        };
    let fallback = if !maps_supported {
        Some(NativeFallback::Map)
    } else if dimension_parameter_unresolved(constraint, parameters) {
        Some(NativeFallback::Parameter)
    } else {
        None
    };
    let parameter = dimension_parameter(constraint)
        .and_then(|reference| resolve_parameter(constraint, reference, parameters));
    let mut places = Members(members);
    let decision = match (&constraint.kind, &parameter, places.0.as_slice()) {
        _ if fallback.is_some() => None,
        (Kind::Angle { flags, .. }, Some(parameter), &[first, second])
            if [first, second]
                .iter()
                .all(|member| member.class() == Some(EntityClass::Line)) =>
        {
            Some(read::RelationDecision::Angle {
                first: first.id.clone(),
                second: second.id.clone(),
                parameter: parameter.clone(),
                flags: *flags,
                sector: cadmpeg_core::text::NonBlankString::new(format!(
                    "inventor:angle-flags:{flags}"
                ))?,
            })
        }
        _ => {
            let stated = stated_relation(constraint, &places.0, axis_lines);
            let value = parameter
                .clone()
                .zip(stated.quantity())
                .and_then(|(parameter, quantity)| ScalarDimension::bound(parameter, quantity));
            match stated.typed(&mut places, value.as_ref(), false) {
                Some(Statement::Relations(relation, further)) if further.is_empty() => {
                    Some(read::RelationDecision::Typed(relation))
                }
                _ => None,
            }
        }
    };
    let decision = match (decision, &constraint.kind) {
        (Some(decision), _) => decision,
        (
            None,
            Kind::CircleParameter { .. }
            | Kind::BlockGroup { .. }
            | Kind::PolygonControl { .. }
            | Kind::PolygonRelation { .. },
        ) => return None,
        (None, kind) => read::RelationDecision::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new(native_kind_name(kind))?,
            native_state: Some(u64::from(constraint.header.state.cast_unsigned())),
            native_flags: Some(match kind {
                Kind::Angle { flags, .. } => u64::from(*flags),
                _ => u64::from(constraint.header.content.flags),
            }),
            entities: places.0.iter().map(|member| member.id.clone()).collect(),
            parameter,
            operands: references
                .iter()
                .map(|(field, reference)| {
                    let field = cadmpeg_core::text::NonBlankString::new(*field)?;
                    Some(native_operand(constraint, field, *reference))
                })
                .collect::<Option<Vec<_>>>()?,
        },
    };
    let relation = read::PendingConstraint {
        decision,
        orientation: relation_orientation(&constraint.kind),
        id: SketchConstraintId::mint(format!(
            "inventor:design:sketch-constraint#{token}-{}",
            constraint.identity.record_ordinal
        ))
        .ok()?,
        sketch,
        native_ref: constraint.id(),
    };
    Some(
        ctx.charge_entities(1, "project Inventor sketch constraint")
            .map(|()| BuiltConstraint { relation, fallback }),
    )
}

const CURVE_END_HINT_MAX_CODE: u32 = 2;

fn solver_hint(constraint: &PmDcSketchConstraint) -> bool {
    let (operands, max_code) = match constraint.kind {
        PmDcSketchConstraintKind::Coincident { first, second }
        | PmDcSketchConstraintKind::Distance { first, second, .. } => ([first, second], 0),
        PmDcSketchConstraintKind::Tangent { first, second, .. }
        | PmDcSketchConstraintKind::Perpendicular { first, second, .. } => {
            ([first, second], CURVE_END_HINT_MAX_CODE)
        }
        PmDcSketchConstraintKind::CircleCenter { entity, center } => ([entity, center], 0),
        PmDcSketchConstraintKind::Midpoint { entity, point, .. } => ([entity, point], 0),
        _ => return false,
    };
    solver_hint_with(constraint, operands, max_code)
}

fn solver_hint_with(
    constraint: &PmDcSketchConstraint,
    operands: [PmDcReference; 2],
    max_code: u32,
) -> bool {
    let header = &constraint.header;
    distinct_operand_keys(
        header.scalar_map.entries().iter().map(|(key, _)| *key),
        operands,
    ) && header
        .reference_map
        .entries()
        .iter()
        .all(|(_, value)| !value.qualified() && value.index() <= max_code)
        && distinct_operand_keys(
            header.reference_map.entries().iter().map(|(key, _)| *key),
            operands,
        )
}

fn coincident_spline_hint(
    ctx: &DecodeContext<'_>,
    constraint: &PmDcSketchConstraint,
    members: &[&read::ReadEntity],
) -> Result<bool, ResourceLimit> {
    let PmDcSketchConstraintKind::Coincident { first, second } = constraint.kind else {
        return Ok(false);
    };
    let [first_member, second_member] = members else {
        return Ok(false);
    };
    if !solver_hint_with(constraint, [first, second], CURVE_END_HINT_MAX_CODE) {
        return Ok(false);
    }
    let (spline_ref, curve, point) = match (&first_member.curve.planar, &second_member.curve.planar)
    {
        (Some(PlanarCurve::Nurbs(curve)), Some(PlanarCurve::Point(point))) => {
            (first, curve, point.get())
        }
        (Some(PlanarCurve::Point(point)), Some(PlanarCurve::Nurbs(curve))) => {
            (second, curve, point.get())
        }
        _ => return Ok(false),
    };
    let header = &constraint.header;
    if header
        .reference_map
        .entries()
        .iter()
        .any(|(key, value)| value.index() > 0 && *key != spline_ref)
    {
        return Ok(false);
    }
    let Some((_, parameter)) = header
        .scalar_map
        .entries()
        .iter()
        .find(|(key, _)| *key == spline_ref)
    else {
        return Ok(false);
    };
    spline::point_matches_polynomial_at(ctx, curve, parameter.get(), point)
}

fn distinct_operand_keys(
    keys: impl IntoIterator<Item = PmDcReference>,
    operands: [PmDcReference; 2],
) -> bool {
    let mut seen = [false; 2];
    keys.into_iter().all(|key| {
        key.index() != 0
            && operands
                .iter()
                .position(|operand| *operand == key)
                .is_some_and(|slot| !std::mem::replace(&mut seen[slot], true))
    })
}

fn resolve_parameter(
    constraint: &PmDcSketchConstraint,
    reference: PmDcReference,
    parameters: &HashMap<String, ParameterId>,
) -> Option<ParameterId> {
    let native = parameter_native_id(constraint.identity.segment_token.as_str(), reference)?;
    parameters.get(&native).cloned()
}

fn parameter_native_id(token: &str, reference: PmDcReference) -> Option<String> {
    let ordinal = reference.record_ordinal()?;
    Some(record_id("parameter", token, ordinal))
}

fn native_operand(
    constraint: &PmDcSketchConstraint,
    field: cadmpeg_core::text::NonBlankString,
    reference: PmDcReference,
) -> read::NativeOperand {
    read::NativeOperand {
        kind: cadmpeg_core::nonblank_literal!("record_reference"),
        field,
        index: reference.index(),
        record: reference
            .index()
            .checked_sub(1)
            .map(|ordinal| record_id("sketch-entity", &constraint.identity.segment_token, ordinal)),
    }
}

pub(crate) fn read_geometry(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<read::ReadCurve> {
    read_placed_geometry(entity, entities, Transform2::identity())
}

fn place_nurbs_curve(
    mut curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    placement: Transform2,
) -> Option<PlanarCurve> {
    curve
        .try_map_control_points(|_, point| {
            let placed = placement.apply_point(point.get());
            cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(
                placed.u * MM_PER_CM,
                placed.v * MM_PER_CM,
            ))
            .ok_or(())
        })
        .ok()?;
    Some(PlanarCurve::Nurbs(curve))
}

fn read_placed_geometry(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    placement: Transform2,
) -> Option<read::ReadCurve> {
    let place = |point: [FiniteReal; 2]| finite_pair(placement.apply_point(sketch_point(point)));
    let turn = |vector: [FiniteReal; 2]| finite_pair(placement.apply_vector(sketch_point(vector)));
    let resolve_point =
        |token: &str, reference: u32| place(resolve_point(token, reference, entities)?);
    match &entity.kind {
        PmDcSketchEntityKind::Spline { .. } => {
            let Some(curve) = spline::resolved_curve(entity, entities) else {
                return Some(read::ReadCurve::native(cadmpeg_core::nonblank_literal!(
                    "spline"
                )));
            };
            Some(read::ReadCurve::geometric(place_nurbs_curve(
                curve, placement,
            )?))
        }
        PmDcSketchEntityKind::MemberCurve { .. } => {
            let Some(curve) = member_curve::resolved_curve(entity, entities) else {
                return Some(read::ReadCurve::native(cadmpeg_core::nonblank_literal!(
                    "member_curve"
                )));
            };
            Some(read::ReadCurve::geometric(place_nurbs_curve(
                curve, placement,
            )?))
        }
        PmDcSketchEntityKind::Point { position, .. } => Some(read::ReadCurve::geometric(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(
                cadmpeg_ir::scalar::FinitePoint2::new(neutral_point(place(*position)?))?,
            ),
        )),
        PmDcSketchEntityKind::Line {
            points,
            origin,
            direction,
            ..
        } => {
            let [start, end, ..] = points.references() else {
                return None;
            };
            let start = resolve_point(entity.identity.segment_token.as_str(), start.index())?;
            let end = resolve_point(entity.identity.segment_token.as_str(), end.index())?;
            if !line_carrier_matches(
                place(*origin)?.map(FiniteReal::get),
                turn(*direction)?.map(FiniteReal::get),
                start.map(FiniteReal::get),
                end.map(FiniteReal::get),
            ) {
                return None;
            }
            Some(read::ReadCurve::geometric(
                cadmpeg_ir::design::ops::sketch::PlanarCurve::Line {
                    start: cadmpeg_ir::scalar::FinitePoint2::new(neutral_point(start))?,
                    end: cadmpeg_ir::scalar::FinitePoint2::new(neutral_point(end))?,
                },
            ))
        }
        PmDcSketchEntityKind::Circle {
            points,
            center,
            radius,
            state,
            ..
        } => {
            let token = entity.identity.segment_token.as_str();
            let center_cm = resolve_point(token, center.index())?;
            let stored_radius = radius.get();
            let center = cadmpeg_ir::scalar::FinitePoint2::new(neutral_point(center_cm))?;
            let radius = cadmpeg_ir::scalar::PositiveLength::new(stored_radius * MM_PER_CM)?;
            let curve = match (curve_ends(points)?, *state) {
                (CurveEnds::Closed, CIRCLE_STATE_FULL) => {
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { center, radius }
                }
                (CurveEnds::Bounded(start, end), CIRCLE_STATE_ARC) => {
                    let start = resolve_point(token, start.index())?;
                    let end = resolve_point(token, end.index())?;
                    let (start, end) = if mirrored(placement) {
                        (end, start)
                    } else {
                        (start, end)
                    };
                    let start_angle = arc_end_angle(center_cm, stored_radius, start)?;
                    let end_angle = arc_end_angle(center_cm, stored_radius, end)?;
                    let sweep = f64::rem_euclid(end_angle - start_angle, std::f64::consts::TAU);
                    if sweep == 0.0 {
                        return None;
                    }
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Arc {
                        center,
                        radius,
                        start: Angle::new(start_angle)?,
                        end: Angle::new(start_angle + sweep)?,
                    }
                }
                _ => return None,
            };
            Some(read::ReadCurve::geometric(curve))
        }
        PmDcSketchEntityKind::Ellipse {
            points,
            center,
            major_direction,
            major_radius,
            minor_radius,
            ..
        } => {
            let closed = curve::closed_ellipse(entity);
            let bounded = !closed && curve::bounded_ellipse(entity);
            if !closed && !bounded {
                return Some(read::ReadCurve::native(cadmpeg_core::nonblank_literal!(
                    "ellipse"
                )));
            }
            let token = entity.identity.segment_token.as_str();
            let center = resolve_point(token, center.index())?;
            let major_direction = turn(*major_direction)?;
            let norm = major_direction[0].get().hypot(major_direction[1].get());
            if !norm.is_finite() || norm <= f64::EPSILON {
                return None;
            }
            let range = if bounded {
                let CurveEnds::Bounded(start, end) = curve_ends(points)? else {
                    return None;
                };
                let start = resolve_point(token, start.index())?;
                let end = resolve_point(token, end.index())?;
                let (start, end) = if mirrored(placement) {
                    (end, start)
                } else {
                    (start, end)
                };
                let first = ellipse_end_angle(
                    center,
                    major_direction,
                    major_radius.get(),
                    minor_radius.get(),
                    start,
                )?;
                let last = ellipse_end_angle(
                    center,
                    major_direction,
                    major_radius.get(),
                    minor_radius.get(),
                    end,
                )?;
                let sweep = f64::rem_euclid(last - first, std::f64::consts::TAU);
                if sweep == 0.0 {
                    return None;
                }
                Some([first, first + sweep])
            } else {
                None
            };
            let axes = cadmpeg_ir::design::ops::sketch::EllipseAxes {
                range,
                ..cadmpeg_ir::design::ops::sketch::EllipseAxes::new(
                    major_direction[1].get().atan2(major_direction[0].get()),
                    [major_radius.get(), minor_radius.get()],
                )
            }
            .major_first();
            let major_angle = Angle::new(axes.angle)?;
            let (sin, cos) =
                cadmpeg_ir::math::portable::Portable::portable_sin_cos(major_angle.get());
            let major = cadmpeg_ir::scalar::UnitVector2::new([cos, sin])?;
            let range = match axes.range {
                Some([first, last]) => Some([Angle::new(first)?, Angle::new(last)?]),
                None => None,
            };
            Some(read::ReadCurve::geometric(
                cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
                    center: cadmpeg_ir::scalar::FinitePoint2::new(neutral_point(center))?,
                    major,
                    radii: [
                        cadmpeg_ir::scalar::PositiveLength::new(axes.radii[0] * MM_PER_CM)?,
                        cadmpeg_ir::scalar::PositiveLength::new(axes.radii[1] * MM_PER_CM)?,
                    ],
                    range,
                },
            ))
        }
        PmDcSketchEntityKind::BlockInstance { .. }
        | PmDcSketchEntityKind::BlockMember { .. }
        | PmDcSketchEntityKind::Polygon { .. } => None,
    }
}

fn endpoints_lie_on_carrier(
    origin: [f64; 2],
    direction: [f64; 2],
    start: [f64; 2],
    end: [f64; 2],
) -> bool {
    let scale = direction[0].abs().max(direction[1].abs());
    if !scale.is_finite() || scale == 0.0 {
        return false;
    }
    let dx = direction[0] / scale;
    let dy = direction[1] / scale;
    let length = dx.hypot(dy);
    if !length.is_finite() || length == 0.0 {
        return false;
    }
    let span_x = end[0] - start[0];
    let span_y = end[1] - start[1];
    if !span_x.is_finite() || !span_y.is_finite() {
        return false;
    }
    let span = span_x.hypot(span_y);
    if !span.is_finite() || span == 0.0 {
        return false;
    }
    let distance = |point: [f64; 2]| -> Option<f64> {
        let ox = point[0] - origin[0];
        let oy = point[1] - origin[1];
        if !ox.is_finite() || !oy.is_finite() {
            return None;
        }
        let cross = dx.mul_add(oy, -(dy * ox));
        if !cross.is_finite() {
            return None;
        }
        let distance = cross.abs() / length;
        distance.is_finite().then_some(distance)
    };
    match (distance(start), distance(end)) {
        (Some(start), Some(end)) => {
            start <= EPS_SKETCH_LINE_ON_CARRIER_CM
                && end <= EPS_SKETCH_LINE_ON_CARRIER_CM
                && start < span
                && end < span
        }
        _ => false,
    }
}

fn line_carrier_matches(
    origin: [f64; 2],
    direction: [f64; 2],
    start: [f64; 2],
    end: [f64; 2],
) -> bool {
    let Some(unit) =
        cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(direction[0], direction[1], 0.0))
            .and_then(cadmpeg_ir::scalar::FiniteVector3::unit_nonzero)
    else {
        return false;
    };
    let span = Vector3::new(end[0] - start[0], end[1] - start[1], 0.0);
    let span_scale = span.x.abs().max(span.y.abs());
    let Some(span) = cadmpeg_ir::scalar::FiniteVector3::new(span)
        .and_then(cadmpeg_ir::scalar::FiniteVector3::unit_nonzero)
    else {
        return false;
    };
    let parallel_error = (unit.x * span.y - unit.y * span.x).abs();
    if parallel_error > EPS_SKETCH_LINE_CARRIER_MATCHES_E10 {
        return false;
    }
    if endpoints_lie_on_carrier(origin, direction, start, end) {
        return true;
    }
    let from_origin = Vector3::new(start[0] - origin[0], start[1] - origin[1], 0.0);
    if !from_origin.x.is_finite() || !from_origin.y.is_finite() {
        return false;
    }
    let offset_scale = from_origin.x.abs().max(from_origin.y.abs());
    if offset_scale == 0.0 {
        return true;
    }
    let Some(exponent) =
        cadmpeg_ir::scalar::power_of_two_bound(direction[0].abs().max(direction[1].abs()))
    else {
        return false;
    };
    let Some(neg_exponent) = exponent.checked_neg() else {
        return false;
    };
    let [Some(dx), Some(dy)] = direction.map(|value| {
        cadmpeg_ir::scalar::scale_power_of_two(value, neg_exponent)
            .map(cadmpeg_ir::scalar::FiniteReal::get)
    }) else {
        return false;
    };
    // Scale position and span separately so a subnormal perpendicular offset
    // survives the determinant and a distant origin cannot overflow it.
    let (Some(offset_exponent), Some(span_exponent)) = (
        cadmpeg_ir::scalar::power_of_two_bound(offset_scale),
        cadmpeg_ir::scalar::power_of_two_bound(span_scale),
    ) else {
        return false;
    };
    let Some(neg_offset_exponent) = offset_exponent.checked_neg() else {
        return false;
    };
    let [Some(x), Some(y)] = [from_origin.x, from_origin.y].map(|value| {
        cadmpeg_ir::scalar::scale_power_of_two(value, neg_offset_exponent)
            .map(cadmpeg_ir::scalar::FiniteReal::get)
    }) else {
        return false;
    };
    let Some(neg_span_exponent) = span_exponent.checked_neg() else {
        return false;
    };
    let Some(scaled_span) = cadmpeg_ir::scalar::scale_power_of_two(span_scale, neg_span_exponent)
        .map(cadmpeg_ir::scalar::FiniteReal::get)
    else {
        return false;
    };
    let right = dy * x;
    let determinant = dx.mul_add(y, -right) - dy.mul_add(x, -right);
    let carrier_error = determinant.abs() / dx.hypot(dy) / scaled_span;
    let Some(exponent_delta) = offset_exponent.checked_sub(span_exponent) else {
        return false;
    };
    cadmpeg_ir::scalar::scale_power_of_two(carrier_error, exponent_delta)
        .is_some_and(|error| error.get() <= EPS_SKETCH_LINE_CARRIER_MATCHES_E10)
}

fn resolve_point(
    token: &str,
    reference: u32,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<[FiniteReal; 2]> {
    let entity = entities
        .get(&(token, reference.checked_sub(1)?))
        .and_then(Option::as_ref)?;
    let PmDcSketchEntityKind::Point { position, .. } = entity.kind else {
        return None;
    };
    Some(position)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CurveEnds {
    Closed,
    Bounded(PmDcReference, PmDcReference),
}

fn curve_ends(points: &PmDcReferenceList) -> Option<CurveEnds> {
    let [start, end, ..] = points.references() else {
        return None;
    };
    let null = |reference: &PmDcReference| reference.index() == 0 && !reference.qualified();
    match (null(start), null(end)) {
        (true, true) => Some(CurveEnds::Closed),
        (false, false) if start.index() != 0 && end.index() != 0 => {
            Some(CurveEnds::Bounded(*start, *end))
        }
        _ => None,
    }
}

fn arc_end_angle(center: [FiniteReal; 2], radius: f64, end: [FiniteReal; 2]) -> Option<f64> {
    let du = end[0].get() - center[0].get();
    let dv = end[1].get() - center[1].get();
    ((du.hypot(dv) - radius).abs() <= EPS_SKETCH_ARC_END_ON_CIRCLE_CM).then(|| dv.atan2(du))
}

fn ellipse_end_angle(
    center: [FiniteReal; 2],
    direction: [FiniteReal; 2],
    first_radius: f64,
    second_radius: f64,
    end: [FiniteReal; 2],
) -> Option<f64> {
    let norm = direction[0].get().hypot(direction[1].get());
    if !norm.is_finite() || norm <= f64::EPSILON || first_radius <= 0.0 || second_radius <= 0.0 {
        return None;
    }
    let ux = direction[0].get() / norm;
    let uy = direction[1].get() / norm;
    let du = end[0].get() - center[0].get();
    let dv = end[1].get() - center[1].get();
    let u = (du * ux + dv * uy) / first_radius;
    let v = (dv * ux - du * uy) / second_radius;
    ((u.hypot(v) - 1.0).abs() <= EPS_SKETCH_ELLIPSE_END_ON_CURVE).then(|| v.atan2(u))
}

fn neutral_point(value: [FiniteReal; 2]) -> Point2 {
    Point2::new(value[0].get() * MM_PER_CM, value[1].get() * MM_PER_CM)
}

fn names_stored_center(
    binding: &read::CenterBinding,
    sketch: &cadmpeg_ir::design::ids::SketchId,
    read_by_id: &HashMap<&cadmpeg_ir::design::ids::SketchEntityId, &read::ReadEntity>,
    raw_by_id: &HashMap<String, Option<&PmDcSketchEntity>>,
    raw_entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> bool {
    let (Some(curve), Some(point)) = (
        read_by_id.get(&binding.curve),
        read_by_id.get(&binding.point),
    ) else {
        return false;
    };
    if &curve.sketch != sketch || &point.sketch != sketch {
        return false;
    }
    let stored = curve
        .native_ref
        .as_deref()
        .and_then(|native| *raw_by_id.get(native)?)
        .and_then(|raw| stored_center_ref(raw, raw_entities));
    stored.is_some() && stored.as_deref() == point.native_ref.as_deref()
}

fn stored_center_ref(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<String> {
    let (PmDcSketchEntityKind::Circle { center, .. }
    | PmDcSketchEntityKind::Ellipse { center, .. }) = &entity.kind
    else {
        return None;
    };
    let ordinal = center.index().checked_sub(1)?;
    entities
        .get(&(entity.identity.segment_token.as_str(), ordinal))
        .copied()
        .flatten()
        .map(Located::id)
}

pub(crate) fn entity_endpoint_refs(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Vec<String> {
    placed_endpoint_refs(entity, entities, Transform2::identity())
}

fn placed_endpoint_refs(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    placement: Transform2,
) -> Vec<String> {
    let ends: Vec<PmDcReference> = match &entity.kind {
        PmDcSketchEntityKind::Spline { data }
            if spline::resolved_curve(entity, entities).is_some_and(|curve| !curve.periodic()) =>
        {
            data.ordered_end_references()
        }
        PmDcSketchEntityKind::MemberCurve { data }
            if member_curve::resolved_curve(entity, entities)
                .is_some_and(|curve| !curve.periodic()) =>
        {
            data.points.references().get(..2).unwrap_or(&[]).to_vec()
        }
        PmDcSketchEntityKind::Line { points, .. } => {
            points.references().get(..2).unwrap_or(&[]).to_vec()
        }
        PmDcSketchEntityKind::Circle { points, .. }
        | PmDcSketchEntityKind::Ellipse { points, .. } => match curve_ends(points) {
            Some(CurveEnds::Bounded(..)) => points.references()[..2].to_vec(),
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let mut endpoint_refs = Vec::new();
    for reference in ends {
        if let Some(value) = reference.index().checked_sub(1).and_then(|ordinal| {
            entities
                .get(&(entity.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
        }) {
            endpoint_refs.push(value.id());
        }
    }
    let round = matches!(
        entity.kind,
        PmDcSketchEntityKind::Circle { .. } | PmDcSketchEntityKind::Ellipse { .. }
    );
    if mirrored(placement) && round {
        endpoint_refs.reverse();
    }
    endpoint_refs
}

struct PlacementAxes {
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
}

fn placement_axes(
    sketch: &PmDcSketch,
    transforms: &HashMap<(&str, u32), Option<&PmDcTransform>>,
    directions: &HashMap<(&str, u32), Option<&PmDcDirection>>,
) -> Option<PlacementAxes> {
    let transform = transforms
        .get(&(
            sketch.identity.segment_token.as_str(),
            sketch.transform.index().checked_sub(1)?,
        ))
        .and_then(Option::as_ref)?;
    let direction = directions
        .get(&(
            sketch.identity.segment_token.as_str(),
            sketch.direction.index().checked_sub(1)?,
        ))
        .and_then(Option::as_ref)?;
    let (placement, scale) = transform
        .matrix
        .placement()?
        .scaled_rigid(EPS_SKETCH_PROJECT_PLACEMENT_E10)?;
    if (scale.get() - 1.0).abs() > EPS_SKETCH_PROJECT_PLACEMENT_E10 {
        return None;
    }
    let [u_axis, _, normal] = placement.linear_columns();
    let u_axis = u_axis.get().unit()?;
    let normal = normal.get().unit()?;
    if cadmpeg_ir::topology::parallel::directions(
        cadmpeg_ir::scalar::UnitVector3::normalized(normal)?,
        direction.unit()?,
        (2.0 * EPS_SKETCH_PROJECT_PLACEMENT_E10).sqrt(),
    ) != Some(cadmpeg_ir::topology::Sense::Forward)
    {
        return None;
    }
    let origin = placement.translation().get();
    Some(PlacementAxes {
        origin: Point3::new(origin.x, origin.y, origin.z),
        normal,
        u_axis,
    })
}

pub(crate) fn project_placement(
    sketch: &PmDcSketch,
    transforms: &HashMap<(&str, u32), Option<&PmDcTransform>>,
    directions: &HashMap<(&str, u32), Option<&PmDcDirection>>,
) -> Option<read::PlaneFrame> {
    let axes = placement_axes(sketch, transforms, directions)?;
    read::PlaneFrame::new(axes.origin, axes.normal, axes.u_axis)
}

fn build_profiles(entities: &[&read::ReadEntity]) -> Vec<Vec<read::CurveUse>> {
    let mut profiles = Vec::new();
    let mut curves = Vec::new();
    let mut ref_ends = Vec::new();
    for (position, entity) in entities.iter().enumerate() {
        if entity.is_construction() || entity.is_point() {
            continue;
        }
        let closed = matches!(
            entity.curve.planar,
            Some(PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { range: None, .. })
        ) || spline::is_closed(&entity.curve);
        if closed {
            profiles.push((
                position,
                vec![read::CurveUse {
                    entity: entity.id.clone(),
                    reversed: false,
                }],
            ));
        } else if let (Some(_), [start, end]) =
            (&entity.curve.planar, entity.endpoint_refs.as_slice())
        {
            curves.push(position);
            ref_ends.push([start.as_str(), end.as_str()]);
        }
    }
    let is_line = |index: usize| {
        matches!(
            entities[curves[index]].curve.planar,
            Some(PlanarCurve::Line { .. })
        )
    };
    let mut used = vec![false; curves.len()];
    for links in loops(&ref_ends).closed {
        if links.len() > 1 && bounds_area(&links, is_line) {
            for link in &links {
                used[link.curve] = true;
            }
            let uses = links.iter().map(|link| read::CurveUse {
                entity: entities[curves[link.curve]].id.clone(),
                reversed: link.reversed,
            });
            profiles.push((curves[links[0].curve], uses.collect()));
        }
    }
    let mut grid = cadmpeg_ir::math::point_grid::PointGrid::<_, 2>::new(crate::units::EPS_POINT_MM);
    let (rest, point_ends): (Vec<usize>, Vec<[usize; 2]>) = (0..curves.len())
        .filter(|&index| !used[index])
        .filter_map(|index| {
            let [start, end] = entities[curves[index]].curve.planar.as_ref()?.ends()?;
            Some((index, [grid.weld(start.get()), grid.weld(end.get())]))
        })
        .unzip();
    for links in loops(&point_ends).closed {
        if links.len() > 1 && bounds_area(&links, |index| is_line(rest[index])) {
            let uses = links.iter().map(|link| read::CurveUse {
                entity: entities[curves[rest[link.curve]]].id.clone(),
                reversed: link.reversed,
            });
            profiles.push((curves[rest[links[0].curve]], uses.collect()));
        }
    }
    profiles.sort_by_key(|(first, _)| *first);
    profiles.into_iter().map(|(_, uses)| uses).collect()
}

fn block_placement(matrix: &[[FiniteReal; 3]; 3]) -> Option<Transform2> {
    let [x, y, bottom] = matrix;
    let near = |value: FiniteReal, expected: f64| {
        (value.get() - expected).abs() <= EPS_SKETCH_BLOCK_PLACEMENT_RIGID
    };
    let placement = Transform2::from_finite_rows([*x, *y]);
    (near(bottom[0], 0.0)
        && near(bottom[1], 0.0)
        && near(bottom[2], 1.0)
        && placement.rigid_deviation() <= 2.0 * EPS_SKETCH_BLOCK_PLACEMENT_RIGID)
        .then_some(placement)
}

fn mirrored(placement: Transform2) -> bool {
    placement.orientation().is_some_and(|sign| sign < 0.0)
}

fn sketch_point([x, y]: [FiniteReal; 2]) -> Point2 {
    Point2::new(x.get(), y.get())
}

fn finite_pair(point: Point2) -> Option<[FiniteReal; 2]> {
    Some([FiniteReal::new(point.u)?, FiniteReal::new(point.v)?])
}

#[cfg(test)]
pub(crate) fn block_definition_curves<'a>(
    instance: &PmDcSketchEntity,
    entities: impl IntoIterator<Item = &'a PmDcSketchEntity>,
) -> Vec<&'a PmDcSketchEntity> {
    let mut curves = raw_block_definition_curves(instance, entities);
    curves.sort_by_key(|entity| entity.identity.record_ordinal);
    curves
}

pub(crate) fn block_definition_curves_ordered<'a>(
    instance: &PmDcSketchEntity,
    entities: impl IntoIterator<Item = &'a PmDcSketchEntity>,
    associative_id: impl Fn(&PmDcSketchEntity) -> Option<i64>,
) -> Vec<&'a PmDcSketchEntity> {
    let mut curves = raw_block_definition_curves(instance, entities);
    curves.sort_by_key(|entity| {
        let assoc = associative_id(entity);
        (assoc.is_none(), assoc, entity.identity.record_ordinal)
    });
    curves
}

fn raw_block_definition_curves<'a>(
    instance: &PmDcSketchEntity,
    entities: impl IntoIterator<Item = &'a PmDcSketchEntity>,
) -> Vec<&'a PmDcSketchEntity> {
    let PmDcSketchEntityKind::BlockInstance { definition, .. } = instance.kind else {
        return Vec::new();
    };
    entities
        .into_iter()
        .filter(|entity| {
            entity.identity.segment_token == instance.identity.segment_token
                && entity.sketch.index() == definition.index()
                && curve::is_curve(entity)
        })
        .collect()
}

pub(crate) fn block_curve_offsets(curves: &[&PmDcSketchEntity]) -> Option<Vec<u32>> {
    let full_circle = |entity: &PmDcSketchEntity| {
        matches!(
            &entity.kind,
            PmDcSketchEntityKind::Circle { points, .. }
                if curve_ends(points) == Some(CurveEnds::Closed)
        )
    };
    let mut offsets = vec![0; curves.len()];
    let mut next = 0u32;
    for (offset, _) in offsets
        .iter_mut()
        .zip(curves)
        .filter(|(_, curve)| full_circle(curve))
    {
        *offset = next;
        next = next.checked_add(1)?;
    }
    let mut numbered = HashSet::new();
    for (offset, curve) in offsets.iter_mut().zip(curves) {
        if full_circle(curve) {
            continue;
        }
        let (PmDcSketchEntityKind::Line { points, .. }
        | PmDcSketchEntityKind::Circle { points, .. }) = &curve.kind
        else {
            return None;
        };
        let [start, end, ..] = points.references() else {
            return None;
        };
        *offset = next;
        next = next.checked_add(1)?;
        for point in [start, end] {
            if numbered.insert(point.index()) {
                next = next.checked_add(1)?;
            }
        }
    }
    Some(offsets)
}

pub(crate) fn block_curve_id(
    instance: &PmDcSketchEntity,
    curve: &PmDcSketchEntity,
) -> Option<SketchEntityId> {
    SketchEntityId::mint(format!(
        "inventor:design:sketch-entity#{}-{}-{}",
        instance.identity.segment_token,
        instance.identity.record_ordinal,
        curve.identity.record_ordinal
    ))
    .ok()
}

fn place_block_curves(
    instance: &PmDcSketchEntity,
    sketch: &SketchId,
    curves: &[&PmDcSketchEntity],
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    line_decision: impl Fn(&PmDcSketchEntity) -> read::LineDecision,
) -> Option<(Vec<read::ReadEntity>, Vec<read::LineDecision>)> {
    let PmDcSketchEntityKind::BlockInstance { placement, .. } = &instance.kind else {
        return None;
    };
    let placement = block_placement(placement)?;
    let mut placed = Vec::new();
    let mut native = Vec::new();
    for &curve in curves {
        let decision = line_decision(curve);
        if !matches!(decision, read::LineDecision::Project) {
            native.push(decision);
            continue;
        }
        let read_curve = read_placed_geometry(curve, entities, placement)?;
        let read_entity = read::ReadEntity {
            id: block_curve_id(instance, curve)?,
            sketch: sketch.clone(),
            curve: read_curve,
            construction: stated_construction(curve),
            native_ref: Some(curve.id()),
            endpoint_refs: placed_endpoint_refs(curve, entities, placement),
        };
        placed.push(read_entity);
    }
    Some((placed, native))
}

fn sketch_id(sketch: &crate::record_identity::RecordIdentity) -> Option<SketchId> {
    SketchId::mint(format!(
        "inventor:design:sketch#{}-{}",
        sketch.segment_token, sketch.record_ordinal
    ))
    .ok()
}

pub(crate) fn entity_id(entity: &PmDcSketchEntity) -> Option<SketchEntityId> {
    SketchEntityId::mint(format!(
        "inventor:design:sketch-entity#{}-{}",
        entity.identity.segment_token, entity.identity.record_ordinal
    ))
    .ok()
}

pub(crate) type PmDcSketch = Located<PmDcSketchPayload>;

impl RecordPayload for PmDcSketchPayload {
    const KIND: &'static str = "sketch";
}

pub(crate) type FacePlacement = Located<FacePlacementPayload>;

impl RecordPayload for FacePlacementPayload {
    const KIND: &'static str = "face-placement";
}

pub(crate) type PmDcSketchEntity = Located<PmDcSketchEntityPayload>;

impl RecordPayload for PmDcSketchEntityPayload {
    const KIND: &'static str = "sketch-entity";
}

#[cfg(test)]
pub(crate) fn test_entity(
    header: PmDcContentHeader,
    sketch: PmDcReference,
    kind: PmDcSketchEntityKind,
    construction: bool,
    segment: cadmpeg_ir::ids::IdentityKey,
    ordinal: u32,
) -> PmDcSketchEntity {
    Located::new(
        PmDcSketchEntityPayload {
            save_version_major: 19,
            header,
            entity_flags: if construction {
                LINE_CONSTRUCTION_FLAGS
            } else {
                0
            },
            sketch,
            kind,
        },
        crate::record_identity::RecordTypeId::try_from(
            "b4d4fe0e1a1d11d0b94000a0c9a7bd4e".to_owned(),
        )
        .expect("test GUID"),
        segment,
        ordinal,
    )
}

pub(crate) type PmDcTransform = Located<PmDcTransformPayload>;

impl RecordPayload for PmDcTransformPayload {
    const KIND: &'static str = "transform";
}

pub(crate) type PmDcDirection = Located<PmDcDirectionPayload>;

impl RecordPayload for PmDcDirectionPayload {
    const KIND: &'static str = "direction";
}

pub(crate) type PmDcSketchConstraint = Located<PmDcSketchConstraintPayload>;

impl RecordPayload for PmDcSketchConstraintPayload {
    const KIND: &'static str = "sketch-constraint";
}

#[cfg(test)]
use cadmpeg_core::serde_erase::json as json_wire;

#[cfg(test)]
pub(crate) mod tests {
    mod profile_loops;
    pub(crate) mod repeated_blocks;
    use super::{
        block_curve_offsets, block_definition_curves, block_placement, entity_endpoint_refs,
        inventory, json_wire, parse_constraint, parse_direction, parse_entity, parse_sketch,
        parse_transform, placed_endpoint_refs, read_placed_geometry, PmDcSketchConstraint,
        PmDcSketchEntity, PmDcSketchEntityKind, PmDcSketchEntityPayload, PmDcSketchPayload,
        PmDcTransformPayload, SketchConstraintTag, SketchEntityTag, SketchInventory,
        BLOCK_INSTANCE_TYPE, CIRCLE_TYPE, COINCIDENT_TYPE, DIRECTION_TYPE, HORIZONTAL_TYPE,
        LINE_TYPE, MIDPOINT_TYPE, POINT_TYPE, SKETCH_TYPE, TRANSFORM_TYPE,
    };
    use super::{FacePlacementPayload, PmDcContentHeader, FACE_PLACEMENT_TYPE};
    use crate::pmdc::{PmDcReference, PmDcReferenceList};
    use crate::record_identity::Located;
    use crate::rse::SegmentKind;
    use crate::sketch::project;
    use crate::test_support::located;
    use crate::test_support::test_fixtures::assert_issue_refused_before_push;
    use crate::test_support::test_fixtures::with_first_record;
    use crate::test_support::test_fixtures::{
        content, content_at, parse, primary_envelope_fixture,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FiniteReal;

    fn real(value: f64) -> FiniteReal {
        FiniteReal::new(value).expect("finite test scalar")
    }

    fn projection(inventory: &SketchInventory) -> super::SketchProjection {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        project(&ctx, inventory, &[]).expect("sketch projection")
    }

    fn sketch_with_point(member: u32, point_ordinal: u32) -> SketchInventory {
        let mut sketch_bytes = content(0);
        sketch_bytes.extend_from_slice(&0_i32.to_le_bytes());
        sketch_bytes.extend_from_slice(&1_u32.to_le_bytes());
        sketch_bytes.extend(list(8, &[member]));
        sketch_bytes.extend_from_slice(&0_u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&0_u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&[0; 8]);
        sketch_bytes.extend(list(2, &[]));
        let sketch = parse(&sketch_bytes, |_, source| {
            parse_sketch(source, 22).expect("sketch record")
        });
        let point = parse(&point_bytes(1, 1, [0.0, 0.0]), |_, source| {
            parse_entity(SketchEntityTag::Point, source, 22).expect("point record")
        });
        SketchInventory {
            sketches: vec![Located::new(
                sketch,
                crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                0,
            )],
            entities: vec![Located::new(
                point,
                crate::record_identity::RecordTypeId::from_bytes(POINT_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                point_ordinal,
            )],
            ..SketchInventory::default()
        }
    }

    #[test]
    fn sketch_projection_refuses_entity_limit_before_entity_creation() {
        let inventory = sketch_with_point(2, 1);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(matches!(
            project(&ctx, &inventory, &[]),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor sketch entity"
        ));
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(project(&ctx, &inventory, &[]).is_ok());
    }

    #[test]
    fn sketch_reference_cannot_name_the_maximum_record_ordinal() {
        let inventory = sketch_with_point(u32::MAX, u32::MAX);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projection.unresolved_entities, 1);
    }

    #[test]
    fn sketch_projection_refuses_entity_limit_before_sketch_creation() {
        let mut transform = parse(
            &{
                let mut bytes = content(0);
                bytes.extend_from_slice(&0x8421_u16.to_le_bytes());
                bytes.extend_from_slice(&0x7bde_u16.to_le_bytes());
                bytes
            },
            |_, source| parse_transform(source, 22).expect("transform"),
        );
        transform.header.source_index = 0;
        let direction = parse(
            &{
                let mut bytes = content(1);
                bytes.extend_from_slice(&0_u32.to_le_bytes());
                bytes.extend_from_slice(&0.0_f64.to_le_bytes());
                bytes.extend_from_slice(&0.0_f64.to_le_bytes());
                bytes.extend_from_slice(&0.0_f64.to_le_bytes());
                bytes.extend_from_slice(&1.0_f64.to_le_bytes());
                bytes
            },
            |_, source| parse_direction(source, 22).expect("direction"),
        );
        let mut sketch_bytes = content(2);
        sketch_bytes.extend_from_slice(&0_i32.to_le_bytes());
        sketch_bytes.extend_from_slice(&0_u32.to_le_bytes());
        sketch_bytes.extend(list(8, &[]));
        sketch_bytes.extend_from_slice(&1_u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&2_u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&[0; 8]);
        sketch_bytes.extend(list(2, &[]));
        let sketch = parse(&sketch_bytes, |_, source| {
            parse_sketch(source, 22).expect("sketch")
        });
        let inventory = SketchInventory {
            sketches: vec![Located::new(
                sketch,
                crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                2,
            )],
            transforms: vec![Located::new(
                transform,
                crate::record_identity::RecordTypeId::from_bytes(TRANSFORM_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                0,
            )],
            directions: vec![Located::new(
                direction,
                crate::record_identity::RecordTypeId::from_bytes(DIRECTION_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                1,
            )],
            ..SketchInventory::default()
        };
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(matches!(
            project(&ctx, &inventory, &[]),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor sketch"
        ));
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert_eq!(
            project(&ctx, &inventory, &[])
                .expect("project the sketch inventory")
                .reads
                .sketches
                .len(),
            1
        );
    }

    #[test]
    fn sketch_constraint_projection_refuses_entity_limit_before_creation() {
        let mut bytes = constraint_header(0, 0);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.push(1);
        let payload = parse(&bytes, |_, source| {
            parse_constraint(SketchConstraintTag::Horizontal, source, 22)
                .expect("horizontal constraint")
        });
        let constraint = Located::new(
            payload,
            crate::record_identity::RecordTypeId::from_bytes(HORIZONTAL_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            0,
        );
        let entity = test_entity(
            1,
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(finite_point(0.0, 0.0)),
        );
        let entities = std::collections::HashMap::from([(("segment", 0), &entity)]);
        let parameters = std::collections::HashMap::new();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(matches!(
            super::project_constraint(&ctx, &constraint, &entities, &parameters, &std::collections::HashSet::new()),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor sketch constraint"
        ));
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(matches!(
            super::project_constraint(
                &ctx,
                &constraint,
                &entities,
                &parameters,
                &std::collections::HashSet::new()
            ),
            Some(Ok(_))
        ));
    }

    fn inventory_with_record(
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<SketchInventory, CodecError> {
        with_first_record(
            &primary_envelope_fixture(),
            type_id,
            payload,
            policy,
            |segment| segment.kind = SegmentKind::PmDc,
            inventory,
        )
    }

    #[test]
    fn sketch_parse_issue_refuses_entity_limit_before_push() {
        assert_issue_refused_before_push("admit Inventor PmDc sketch issue", |policy| {
            inventory_with_record(TRANSFORM_TYPE, &[], policy).map(|found| found.issues.len())
        });
    }

    fn list(marker: u16, references: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&marker.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(
            &(u32::try_from(references.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        if !references.is_empty() {
            if marker == 8 {
                bytes.extend_from_slice(&0u16.to_le_bytes());
                bytes.extend_from_slice(&0u16.to_le_bytes());
            } else {
                bytes.extend_from_slice(&0u32.to_le_bytes());
                bytes.extend_from_slice(&0u32.to_le_bytes());
            }
            for reference in references {
                bytes.extend_from_slice(&reference.to_le_bytes());
            }
        }
        bytes
    }

    fn entity_prefix(index: u32, sketch: u32, flags: u32) -> Vec<u8> {
        let mut bytes = content(index);
        bytes.extend_from_slice(&flags.to_le_bytes());
        bytes.extend_from_slice(&sketch.to_le_bytes());
        bytes
    }

    fn point_bytes(index: u32, sketch: u32, position: [f64; 2]) -> Vec<u8> {
        let mut bytes = entity_prefix(index, sketch, 0);
        for value in position {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend(list(2, &[]));
        bytes.extend(list(2, &[]));
        bytes
    }

    fn line_bytes(index: u32, sketch: u32, points: &[u32]) -> Vec<u8> {
        let mut bytes = entity_prefix(index, sketch, 0);
        bytes.extend(list(2, points));
        bytes.extend(list(2, &[]));
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
        bytes.extend_from_slice(&0.0f64.to_le_bytes());
        bytes
    }

    fn constraint_header(index: u32, parameter: u32) -> Vec<u8> {
        let mut bytes = content(index);
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
        bytes.extend_from_slice(&0x8000_000cu32.to_le_bytes());
        bytes.extend(list(6, &[]));
        bytes.extend(list(6, &[]));
        bytes.extend_from_slice(&parameter.to_le_bytes());
        bytes
    }

    fn closed_square_inventory() -> (SketchInventory, PmDcSketchPayload) {
        let mut transform = parse(
            &{
                let mut bytes = content(0);
                bytes.extend_from_slice(&0x8421u16.to_le_bytes());
                bytes.extend_from_slice(&0x7bdeu16.to_le_bytes());
                bytes
            },
            |_, source| parse_transform(source, 22).expect("transform"),
        );
        let direction = parse(
            &{
                let mut bytes = content(1);
                bytes.extend_from_slice(&0u32.to_le_bytes());
                bytes.extend_from_slice(&0.0f64.to_le_bytes());
                bytes.extend_from_slice(&0.0f64.to_le_bytes());
                bytes.extend_from_slice(&0.0f64.to_le_bytes());
                bytes.extend_from_slice(&1.0f64.to_le_bytes());
                bytes
            },
            |_, source| parse_direction(source, 22).expect("direction"),
        );
        let mut sketch_bytes = content(2);
        sketch_bytes.extend_from_slice(&0i32.to_le_bytes());
        sketch_bytes.extend_from_slice(&8u32.to_le_bytes());
        sketch_bytes.extend(list(8, &[4, 5, 6, 7, 8, 9, 10, 11]));
        sketch_bytes.extend_from_slice(&1u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&2u32.to_le_bytes());
        sketch_bytes.extend_from_slice(&[0; 8]);
        sketch_bytes.extend(list(2, &[]));
        let sketch = parse(&sketch_bytes, |_, source| {
            parse_sketch(source, 22).expect("sketch")
        });
        let points = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [0.0, 1.0]];
        let mut entities = points
            .into_iter()
            .enumerate()
            .map(|(index, position)| {
                parse(
                    &point_bytes(
                        u32::try_from(index).expect("fixture value fits u32") + 3,
                        3,
                        position,
                    ),
                    |_, source| parse_entity(SketchEntityTag::Point, source, 22).expect("point"),
                )
            })
            .collect::<Vec<_>>();
        for (index, endpoints) in [[4, 5], [5, 6], [6, 7], [7, 4]].into_iter().enumerate() {
            let mut line = parse(
                &line_bytes(
                    u32::try_from(index).expect("fixture value fits u32") + 7,
                    3,
                    &endpoints,
                ),
                |_, source| parse_entity(SketchEntityTag::Line, source, 22).expect("line"),
            );
            let start = points[cadmpeg_core::decode::index_from_u32(endpoints[0]) - 4];
            let end = points[cadmpeg_core::decode::index_from_u32(endpoints[1]) - 4];
            let PmDcSketchEntityKind::Line {
                origin, direction, ..
            } = &mut line.kind
            else {
                panic!("generated line")
            };
            *origin = start.map(real);
            *direction = [real(end[0] - start[0]), real(end[1] - start[1])];
            entities.push(line);
        }
        transform.header.source_index = 0;
        let transform = Located::new(
            transform,
            crate::record_identity::RecordTypeId::from_bytes(TRANSFORM_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            0,
        );
        let direction = Located::new(
            direction,
            crate::record_identity::RecordTypeId::from_bytes(DIRECTION_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            1,
        );
        let located_sketch = Located::new(
            sketch.clone(),
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        let entities = entities
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                let type_id = if index < 4 { POINT_TYPE } else { LINE_TYPE };
                Located::new(
                    value,
                    crate::record_identity::RecordTypeId::from_bytes(type_id),
                    cadmpeg_ir::identity_key!("segment"),
                    u32::try_from(index).expect("fixture value fits u32") + 3,
                )
            })
            .collect();
        let inventory = SketchInventory {
            sketches: vec![located_sketch],
            entities,
            transforms: vec![transform],
            directions: vec![direction],
            ..SketchInventory::default()
        };
        (inventory, sketch)
    }

    #[test]
    fn a_curve_with_an_unknown_flag_bit_stays_out_of_the_profile_table() {
        let (mut inventory, _) = closed_square_inventory();
        let line = inventory
            .entities
            .iter()
            .position(|entity| matches!(entity.kind, PmDcSketchEntityKind::Line { .. }))
            .expect("square side");
        let mut payload = PmDcSketchEntityPayload::clone(&inventory.entities[line]);
        payload.entity_flags = 0x20;
        let identity = inventory.entities[line].identity.clone();
        inventory.entities[line] = Located::new(
            payload,
            identity.type_id.clone(),
            identity.segment_token.clone(),
            identity.record_ordinal,
        );
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.unresolved_construction, 1);
        assert_eq!(projected.reads.entities.len(), 8);
        assert!(projected.reads.sketches[0].profiles.is_empty());
    }

    #[test]
    fn open_cubic_projection_requires_a_closed_owning_graph() {
        for pole_count in [4, 5, 8] {
            for incompatible_arc in [false, true] {
                let (mut inventory, mut sketch) = closed_square_inventory();
                inventory.entities =
                    crate::test_support::sketch_curves::open_cubic_entities_with(pole_count, 2.0)
                        .into_iter()
                        .map(|entity| {
                            located(
                                PmDcSketchEntityPayload::clone(&entity),
                                entity.kind.record_type_id(),
                                entity.identity.record_ordinal,
                            )
                        })
                        .collect();
                let mut references = vec![4, 5, 8];
                if incompatible_arc {
                    let arc = parse(&circle_bytes(8, 3, [4, 5], 4, 0), |_, source| {
                        parse_entity(SketchEntityTag::Circle, source, 22).expect("arc")
                    });
                    inventory.entities.push(located(arc, CIRCLE_TYPE, 8));
                    references.push(9);
                }
                let (marker, metadata, _) = sketch.entities.clone().into_parts();
                sketch.entities = PmDcReferenceList::new(
                    marker,
                    metadata,
                    references
                        .into_iter()
                        .map(PmDcReference::from_packed)
                        .collect(),
                )
                .expect("cubic member list");
                inventory.sketches[0] = Located::new(
                    sketch,
                    crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
                    cadmpeg_ir::identity_key!("segment"),
                    2,
                );
                let arena = DecodeArena::new();
                let (ctx, _) =
                    DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                        .expect("projection context");
                let projected = project(&ctx, &inventory, &[]).expect("cubic projection");
                if incompatible_arc {
                    assert_eq!(projected.unresolved_sketches, 1);
                    assert_eq!(projected.unresolved_entities, 4);
                    assert!(projected.reads.sketches.is_empty());
                    assert!(projected.reads.entities.is_empty());
                } else {
                    assert_eq!(projected.unresolved_sketches, 0);
                    assert_eq!(projected.unresolved_entities, 0);
                    assert_eq!(projected.reads.sketches.len(), 1);
                    assert_eq!(projected.reads.entities.len(), 3);
                    assert!(matches!(
                        projected.reads.entities[2].curve.planar.as_ref(),
                        Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Nurbs(_))
                    ));
                }
            }
        }
    }

    #[test]
    fn projects_generated_closed_square_and_resolved_plane() {
        let (mut inventory, sketch) = closed_square_inventory();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.unresolved_sketches, 0);
        assert_eq!(projected.unresolved_entities, 0);
        assert_eq!(projected.reads.sketches[0].profiles[0].len(), 4);
        assert!(projected.reads.sketches[0].frame.is_some());

        let mut mapped_constraint = content(11);
        mapped_constraint.extend_from_slice(&(-1i32).to_le_bytes());
        mapped_constraint.extend_from_slice(&0u32.to_le_bytes());
        mapped_constraint.extend_from_slice(&6u16.to_le_bytes());
        mapped_constraint.extend_from_slice(&0x3000u16.to_le_bytes());
        mapped_constraint.extend_from_slice(&1u32.to_le_bytes());
        mapped_constraint.extend_from_slice(&[0; 8]);
        mapped_constraint.extend_from_slice(&6u32.to_le_bytes());
        mapped_constraint.extend_from_slice(&0.5f64.to_le_bytes());
        mapped_constraint.extend(list(6, &[]));
        mapped_constraint.extend_from_slice(&0u32.to_le_bytes());
        mapped_constraint.extend_from_slice(&4u32.to_le_bytes());
        mapped_constraint.extend_from_slice(&5u32.to_le_bytes());
        let mapped_constraint = parse(&mapped_constraint, |_, source| {
            parse_constraint(SketchConstraintTag::Coincident, source, 22)
                .expect("mapped coincident")
        });
        inventory.constraints.push(Located::new(
            mapped_constraint,
            crate::record_identity::RecordTypeId::from_bytes(COINCIDENT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            11,
        ));
        let mut sketch = sketch;
        let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
        references.push(PmDcReference::new(12, false).expect("test reference index fits 31 bits"));
        sketch.entities =
            PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        let mapped = project(&ctx, &inventory, &[]).expect("mapped sketch projection");
        assert_eq!(mapped.unresolved_sketches, 0);
        assert_eq!(mapped.unresolved_constraints, 0);
        assert_eq!(mapped.relation_map_native, 1);
        assert_eq!(mapped.reads.sketches.len(), 1);
        assert_eq!(mapped.reads.constraints.len(), 1);
        let relation = &mapped.reads.constraints[0].design.relation;
        let cadmpeg_ir::design::ops::sketch::SketchRelation::Native { kind, .. } = relation else {
            panic!("native relation")
        };
        assert_eq!(kind.as_str(), "inventor:coincident");
    }

    fn circle_bytes(index: u32, sketch: u32, points: [u32; 2], center: u32, state: u8) -> Vec<u8> {
        let mut bytes = entity_prefix(index, sketch, 0);
        bytes.extend(list(2, &points));
        bytes.extend(list(2, &[]));
        bytes.extend_from_slice(&center.to_le_bytes());
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
        bytes.push(state);
        bytes
    }

    fn half_disc_inventory() -> SketchInventory {
        let (mut inventory, mut sketch) = closed_square_inventory();
        let (marker, metadata, _) = sketch.entities.clone().into_parts();
        let references = [4, 5, 6, 7, 8, 9]
            .map(|index| PmDcReference::new(index, false).expect("test reference index fits"));
        sketch.entities = PmDcReferenceList::new(marker, metadata, references.to_vec())
            .expect("half-disc entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        let point = |index, position| {
            parse(&point_bytes(index, 3, position), |_, source| {
                parse_entity(SketchEntityTag::Point, source, 22).expect("point")
            })
        };
        let mut line = parse(&line_bytes(6, 3, &[6, 5, 4]), |_, source| {
            parse_entity(SketchEntityTag::Line, source, 22).expect("line")
        });
        let PmDcSketchEntityKind::Line {
            origin, direction, ..
        } = &mut line.kind
        else {
            panic!("generated line")
        };
        *origin = [real(-1.0), real(0.0)];
        *direction = [real(2.0), real(0.0)];
        let arc = parse(&circle_bytes(7, 3, [5, 6], 4, 0), |_, source| {
            parse_entity(SketchEntityTag::Circle, source, 22).expect("arc")
        });
        inventory.entities = [
            (point(3, [0.0, 0.0]), POINT_TYPE),
            (point(4, [1.0, 0.0]), POINT_TYPE),
            (point(5, [-1.0, 0.0]), POINT_TYPE),
            (line, LINE_TYPE),
            (arc, CIRCLE_TYPE),
        ]
        .into_iter()
        .zip(3..)
        .map(|((value, type_id), ordinal)| {
            Located::new(
                value,
                crate::record_identity::RecordTypeId::from_bytes(type_id),
                cadmpeg_ir::identity_key!("segment"),
                ordinal,
            )
        })
        .collect();
        let mut midpoint = constraint_header(8, 0);
        midpoint.extend_from_slice(&(0x8000_0000u32 | 7).to_le_bytes());
        midpoint.extend_from_slice(&(0x8000_0000u32 | 4).to_le_bytes());
        midpoint.extend_from_slice(&0u32.to_le_bytes());
        let midpoint = parse(&midpoint, |_, source| {
            parse_constraint(SketchConstraintTag::Midpoint, source, 22).expect("midpoint")
        });
        inventory.constraints = vec![Located::new(
            midpoint,
            crate::record_identity::RecordTypeId::from_bytes(MIDPOINT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            8,
        )];
        inventory
    }

    #[test]
    fn projects_a_bounded_circle_record_as_a_counterclockwise_arc_in_a_profile() {
        let inventory = half_disc_inventory();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.unresolved_sketches, 0);
        assert_eq!(projected.unresolved_entities, 0);
        let arc = projected
            .reads
            .entities
            .iter()
            .find_map(|entity| match entity.curve.planar.as_ref() {
                Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Arc {
                    radius,
                    start,
                    end,
                    ..
                }) => Some((radius.get(), start.get(), end.get())),
                _ => None,
            })
            .expect("projected arc");
        assert_eq!(arc, (10.0, 0.0, std::f64::consts::PI));
        assert!(matches!(
            projected
                .reads
                .constraints
                .iter()
                .map(|constraint| &constraint.design.relation)
                .collect::<Vec<_>>()[..],
            [cadmpeg_ir::design::ops::sketch::SketchRelation::Midpoint { .. }]
        ));
        assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
        assert_eq!(projected.reads.sketches[0].profiles[0].len(), 2);
    }

    fn block_instance(ordinal: u32, masks: [u16; 2], placement: &[f64]) -> PmDcSketchEntity {
        let mut bytes = entity_prefix(ordinal, 3, 0);
        for reference in [41u32, 50] {
            bytes.extend_from_slice(&(0x8000_0000 | reference).to_le_bytes());
        }
        bytes.extend_from_slice(&masks[0].to_le_bytes());
        bytes.extend_from_slice(&masks[1].to_le_bytes());
        for value in placement {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&1u32.to_le_bytes());
        let parsed = parse(&bytes, |_, source| {
            parse_entity(SketchEntityTag::BlockInstance, source, 22).expect("block instance")
        });
        located(parsed, BLOCK_INSTANCE_TYPE, ordinal)
    }

    fn block_definition() -> Vec<PmDcSketchEntity> {
        let point = |ordinal, position| {
            let parsed = parse(&point_bytes(ordinal, 41, position), |_, source| {
                parse_entity(SketchEntityTag::Point, source, 22).expect("point")
            });
            located(parsed, POINT_TYPE, ordinal)
        };
        let circle = parse(&circle_bytes(21, 41, [0, 0], 21, 1), |_, source| {
            parse_entity(SketchEntityTag::Circle, source, 22).expect("circle")
        });
        let mut line = parse(&line_bytes(24, 41, &[23, 24]), |_, source| {
            parse_entity(SketchEntityTag::Line, source, 22).expect("line")
        });
        let PmDcSketchEntityKind::Line {
            origin, direction, ..
        } = &mut line.kind
        else {
            panic!("generated line")
        };
        *origin = [real(1.0), real(0.0)];
        *direction = [real(2.0), real(0.0)];
        vec![
            point(20, [0.0, 0.0]),
            located(circle, CIRCLE_TYPE, 21),
            point(22, [1.0, 0.0]),
            point(23, [3.0, 0.0]),
            located(line, LINE_TYPE, 24),
        ]
    }

    fn block_inventory() -> SketchInventory {
        let mut inventory = half_disc_inventory();
        let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
        let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
        references.push(PmDcReference::new(10, false).expect("instance reference"));
        sketch.entities =
            PmDcReferenceList::new(marker, metadata, references).expect("sketch entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        inventory
            .entities
            .push(block_instance(9, [0x010a, 0x00d3], &[5.0, 0.0]));
        inventory.entities.extend(block_definition());
        inventory
    }

    #[test]
    fn project_joins_a_host_arc_and_placed_block_line_into_one_profile() {
        let mut inventory = half_disc_inventory();
        inventory
            .entities
            .retain(|entity| !matches!(entity.kind, PmDcSketchEntityKind::Line { .. }));
        inventory.constraints.clear();
        let mut sketch = PmDcSketchPayload::clone(&inventory.sketches[0]);
        let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
        references.retain(|reference| !matches!(reference.index(), 7 | 9));
        references.push(PmDcReference::new(10, false).expect("instance reference"));
        sketch.entities =
            PmDcReferenceList::new(marker, metadata, references).expect("sketch entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        inventory
            .entities
            .push(block_instance(9, [0x0111, 0x00ca], &[0.0, 0.0]));
        let point = |ordinal, position| {
            let parsed = parse(&point_bytes(ordinal, 41, position), |_, source| {
                parse_entity(SketchEntityTag::Point, source, 22).expect("point")
            });
            located(parsed, POINT_TYPE, ordinal)
        };
        let mut line = parse(&line_bytes(22, 41, &[21, 22]), |_, source| {
            parse_entity(SketchEntityTag::Line, source, 22).expect("line")
        });
        let PmDcSketchEntityKind::Line {
            origin, direction, ..
        } = &mut line.kind
        else {
            panic!("generated line")
        };
        *origin = [real(-1.0), real(0.0)];
        *direction = [real(2.0), real(0.0)];
        inventory.entities.extend([
            point(20, [-1.0, 0.0]),
            point(21, [1.0, 0.0]),
            located(line, LINE_TYPE, 22),
        ]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.reads.sketches.len(), 1);
        assert_eq!(projected.reads.sketches[0].profiles.len(), 1);
        assert_eq!(projected.reads.sketches[0].profiles[0].len(), 2);
    }

    #[test]
    fn a_block_instance_places_its_definition_curves_in_its_sketch() {
        let inventory = block_inventory();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projected = project(&ctx, &inventory, &[]).expect("sketch projection");
        assert_eq!(projected.unresolved_sketches, 0);
        let placed = |ordinal: u32| {
            projected
                .reads
                .entities
                .iter()
                .find(|entity| {
                    entity.id.as_str()
                        == format!("inventor:design:sketch-entity#segment-9-{ordinal}")
                })
                .expect("placed block curve")
        };
        let circle = placed(21);
        assert_eq!(circle.sketch, projected.reads.sketches[0].id);
        assert_eq!(
            circle.native_ref.as_deref(),
            Some("inventor:pmdc:sketch-entity#segment-21")
        );
        assert!(matches!(
            circle.curve.planar.as_ref(),
            Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { center, radius })
                if center.get() == Point2::new(50.0, 0.0) && radius.get() == 10.0
        ));
        assert!(matches!(
            placed(24).curve.planar.as_ref(),
            Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { start, end })
                if start.get() == Point2::new(50.0, 10.0) && end.get() == Point2::new(50.0, 30.0)
        ));
        assert!(projected.reads.sketches[0]
            .profiles
            .iter()
            .any(|profile| profile.len() == 1 && profile[0].entity == circle.id));
    }

    #[test]
    fn a_mirrored_block_placement_reverses_a_placed_arc() {
        let inventory = half_disc_inventory();
        let entities = super::record_index(&inventory.entities);
        let arc = &inventory.entities[4];
        let mirror = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]].map(|row| row.map(real));
        let placement = block_placement(&mirror).expect("rigid placement");
        let geometry =
            read_placed_geometry(arc, &entities, placement).expect("placed arc geometry");
        assert!(matches!(
            geometry.planar,
            Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Arc { start, end, .. })
                if start.get() == std::f64::consts::PI
                    && end.get() == std::f64::consts::TAU
        ));
        assert_eq!(
            placed_endpoint_refs(arc, &entities, placement),
            entity_endpoint_refs(arc, &entities)
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
        );
        let shear = [[1.0, 0.5, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|row| row.map(real));
        assert!(block_placement(&shear).is_none());
    }

    #[test]
    fn block_curve_offsets_number_full_circles_first() {
        let definition = block_definition();
        let mut arc = parse(&circle_bytes(25, 41, [24, 23], 21, 0), |_, source| {
            parse_entity(SketchEntityTag::Circle, source, 22).expect("arc")
        });
        arc.sketch = PmDcReference::new(41, true).expect("definition reference");
        let second_circle = parse(&circle_bytes(26, 41, [0, 0], 21, 1), |_, source| {
            parse_entity(SketchEntityTag::Circle, source, 22).expect("circle")
        });
        let mut entities = definition;
        entities.push(located(arc, CIRCLE_TYPE, 25));
        entities.push(located(second_circle, CIRCLE_TYPE, 26));
        let instance = block_instance(9, [0x0111, 0x00ca], &[0.0, 0.0]);
        let curves = block_definition_curves(&instance, &entities);
        assert_eq!(
            curves
                .iter()
                .map(|curve| curve.identity.record_ordinal)
                .collect::<Vec<_>>(),
            [21, 24, 25, 26]
        );
        assert_eq!(block_curve_offsets(&curves), Some(vec![0, 2, 5, 1]));
    }

    fn hinted_relation(code: u32) -> PmDcSketchConstraint {
        let mut bytes = content(11);
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let map_prefix = |bytes: &mut Vec<u8>| {
            bytes.extend_from_slice(&6u16.to_le_bytes());
            bytes.extend_from_slice(&0x3000u16.to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 8]);
            bytes.extend_from_slice(&8u32.to_le_bytes());
        };
        map_prefix(&mut bytes);
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
        map_prefix(&mut bytes);
        bytes.extend_from_slice(&code.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&4u32.to_le_bytes());
        let parsed = parse(&bytes, |_, source| {
            parse_constraint(SketchConstraintTag::Coincident, source, 22).expect("relation")
        });
        Located::new(
            parsed,
            crate::record_identity::RecordTypeId::from_bytes(COINCIDENT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            11,
        )
    }

    fn as_tangent(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
        crate::test_support::sketch_relations::rewired(relation, "tangent wire", |wire| {
            wire["kind"] = cadmpeg_core::json!({
                "form": "tangent",
                "first": wire["kind"]["first"].clone(),
                "second": wire["kind"]["second"].clone(),
            });
        })
    }

    fn finite_point(x: f64, y: f64) -> cadmpeg_ir::scalar::FinitePoint2 {
        cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(x, y)).expect("point")
    }

    fn test_entity(
        ordinal: u32,
        curve: cadmpeg_ir::design::ops::sketch::PlanarCurve,
    ) -> super::read::ReadEntity {
        crate::test_support::read_entity(
            format!("inventor:test:entity#{ordinal}"),
            cadmpeg_ir::design::ids::SketchId::mint("inventor:test:sketch#1").expect("sketch id"),
            super::read::ReadCurve::geometric(curve),
        )
    }

    fn test_line() -> cadmpeg_ir::design::ops::sketch::PlanarCurve {
        cadmpeg_ir::design::ops::sketch::PlanarCurve::Line {
            start: finite_point(0.0, 0.0),
            end: finite_point(1.0, 0.0),
        }
    }

    fn test_arc() -> cadmpeg_ir::design::ops::sketch::PlanarCurve {
        cadmpeg_ir::design::ops::sketch::PlanarCurve::Arc {
            center: finite_point(0.0, 0.0),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
            start: cadmpeg_ir::scalar::Angle::new(0.0).expect("start angle"),
            end: cadmpeg_ir::scalar::Angle::new(1.0).expect("end angle"),
        }
    }

    fn test_circle() -> cadmpeg_ir::design::ops::sketch::PlanarCurve {
        cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle {
            center: finite_point(0.0, 0.0),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        }
    }

    fn is_typed_with(
        constraint: &PmDcSketchConstraint,
        first: cadmpeg_ir::design::ops::sketch::PlanarCurve,
        second: cadmpeg_ir::design::ops::sketch::PlanarCurve,
    ) -> bool {
        let first = test_entity(7, first);
        let second = test_entity(3, second);
        let entities =
            std::collections::HashMap::from([(("segment", 7), &first), (("segment", 3), &second)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        match super::project_constraint(
            &ctx,
            constraint,
            &entities,
            &std::collections::HashMap::new(),
            &std::collections::HashSet::new(),
        ) {
            Some(Ok(built)) => matches!(
                built.relation.decision,
                super::read::RelationDecision::Typed(_)
            ),
            None => panic!("the operands resolve"),
            Some(Err(error)) => panic!("projection error: {error}"),
        }
    }

    #[test]
    fn a_tangent_hint_code_is_not_validated_as_a_reference() {
        let coincident = hinted_relation(2);
        let parallel =
            crate::test_support::sketch_relations::rewired(&coincident, "parallel wire", |wire| {
                wire["kind"] = cadmpeg_core::json!({
                    "form": "parallel",
                    "first": wire["kind"]["first"].clone(),
                    "second": wire["kind"]["second"].clone(),
                    "orientation": 0,
                });
            });
        let tangent = as_tangent(&coincident);
        let references = crate::validate::sketch_constraint_references;
        assert_eq!(references(&parallel).len(), references(&tangent).len() + 1);
        assert_eq!(references(&parallel).last(), references(&tangent).last());
    }

    #[test]
    fn equal_relations_require_their_operand_kinds() {
        let equal = |tag| {
            let mut bytes = constraint_header(11, 0);
            bytes.extend_from_slice(&8u32.to_le_bytes());
            bytes.extend_from_slice(&4u32.to_le_bytes());
            let payload = parse(&bytes, |_, source| {
                parse_constraint(tag, source, 22).expect("equal relation")
            });
            Located::new(
                payload,
                crate::record_identity::RecordTypeId::from_bytes(COINCIDENT_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                11,
            )
        };
        let length = equal(SketchConstraintTag::EqualLength);
        assert!(is_typed_with(&length, test_line(), test_line()));
        assert!(!is_typed_with(&length, test_line(), test_circle()));
        assert!(!is_typed_with(&length, test_arc(), test_arc()));
        let radius = equal(SketchConstraintTag::EqualRadius);
        assert!(is_typed_with(&radius, test_circle(), test_arc()));
        assert!(!is_typed_with(&radius, test_circle(), test_line()));
    }

    fn constrained_square_inventory() -> SketchInventory {
        let (mut inventory, mut sketch) = closed_square_inventory();
        let mut horizontal = constraint_header(11, 0);
        horizontal.extend_from_slice(&8_u32.to_le_bytes());
        horizontal.push(1);
        let horizontal = parse(&horizontal, |_, source| {
            parse_constraint(SketchConstraintTag::Horizontal, source, 22)
                .expect("horizontal constraint")
        });
        inventory.constraints.push(Located::new(
            horizontal,
            crate::record_identity::RecordTypeId::from_bytes(HORIZONTAL_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            11,
        ));
        let (marker, metadata, mut references) = sketch.entities.clone().into_parts();
        references.push(PmDcReference::new(12, false).expect("test reference index fits 31 bits"));
        sketch.entities =
            PmDcReferenceList::new(marker, metadata, references).expect("extended entity list");
        inventory.sketches[0] = Located::new(
            sketch,
            crate::record_identity::RecordTypeId::from_bytes(SKETCH_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            2,
        );
        inventory
    }

    #[test]
    fn duplicated_sketch_record_keys_are_unresolved_and_not_projected() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let unique = project(&ctx, &constrained_square_inventory(), &[]).expect("projection");
        assert_eq!(
            (
                unique.reads.sketches.len(),
                unique.reads.entities.len(),
                unique.reads.constraints.len()
            ),
            (1, 8, 1)
        );

        let duplications: [fn(&mut SketchInventory); 3] = [
            |inventory| inventory.entities.push(inventory.entities[4].clone()),
            |inventory| inventory.sketches.push(inventory.sketches[0].clone()),
            |inventory| inventory.constraints.push(inventory.constraints[0].clone()),
        ];
        for duplicate in duplications {
            let mut inventory = constrained_square_inventory();
            duplicate(&mut inventory);
            let projected = project(&ctx, &inventory, &[]).expect("projection");
            assert!(projected.reads.sketches.is_empty());
            assert!(projected.reads.entities.is_empty());
            assert!(projected.reads.constraints.is_empty());
            assert_eq!(
                (
                    projected.unresolved_sketches,
                    projected.unresolved_entities,
                    projected.unresolved_constraints
                ),
                (
                    inventory.sketches.len(),
                    inventory.entities.len(),
                    inventory.constraints.len()
                )
            );
        }
    }
    #[test]
    fn point_tail_wire_requires_both_fields() {
        let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
        let mut wire = cadmpeg_core::json!({
            "form": "point", "position": [0.0, 0.0],
            "endpoint_of": list.clone(), "center_of": list.clone(),
            "state": null, "associations": null
        });
        let point: PmDcSketchEntityKind =
            json_wire::from_value(wire.clone()).expect("paired point fixture round-trips");
        assert_eq!(
            json_wire::to_value(point).expect("paired point fixture round-trips"),
            wire
        );
        wire["state"] = cadmpeg_core::json!(0);
        assert!(json_wire::from_value::<PmDcSketchEntityKind>(wire.clone()).is_err());
        wire["associations"] = list;
        let point: PmDcSketchEntityKind =
            json_wire::from_value(wire.clone()).expect("paired point fixture round-trips");
        assert_eq!(
            json_wire::to_value(point).expect("paired point fixture round-trips"),
            wire
        );
        wire["state"] = serde_json::Value::Null;
        assert!(json_wire::from_value::<PmDcSketchEntityKind>(wire).is_err());
    }
    #[test]
    fn transform_prefix_wire_is_constant_or_absent() {
        let mut bytes = content(1);
        bytes.extend_from_slice(&0x8421u16.to_le_bytes());
        bytes.extend_from_slice(&0x7bdeu16.to_le_bytes());
        let transform = parse(&bytes, |_, source| {
            parse_transform(source, 22).expect("constant-prefix transform fixture is valid")
        });
        let mut wire =
            json_wire::to_value(transform).expect("constant-prefix transform fixture is valid");
        for (prefix, present) in [
            (serde_json::Value::Null, false),
            (cadmpeg_core::json!(515), true),
        ] {
            wire["prefix"] = prefix;
            let parsed: PmDcTransformPayload = json_wire::from_value(wire.clone())
                .expect("constant-prefix transform fixture is valid");
            assert_eq!(parsed.prefix_present, present);
            assert_eq!(
                json_wire::to_value(parsed).expect("constant-prefix transform fixture is valid"),
                wire
            );
        }
        wire["prefix"] = cadmpeg_core::json!(516);
        assert!(json_wire::from_value::<PmDcTransformPayload>(wire.clone()).is_err());
        wire.as_object_mut()
            .expect("constant-prefix transform fixture is valid")
            .remove("prefix");
        assert!(
            !json_wire::from_value::<PmDcTransformPayload>(wire)
                .expect("constant-prefix transform fixture is valid")
                .prefix_present
        );
    }
    #[test]
    fn sketch_carrier_agreement_is_independent_of_scale() {
        for scale in [f64::from_bits(1), 5e-11, 1.0, 1e200] {
            assert!(super::line_carrier_matches(
                [0.0, 0.0],
                [scale, 0.0],
                [scale, 0.0],
                [2.0 * scale, 0.0],
            ));
            assert!(super::line_carrier_matches(
                [0.0, 0.0],
                [scale, 0.0],
                [0.0, 0.0],
                [scale, 0.0],
            ));
            assert!(!super::line_carrier_matches(
                [0.0, 0.0],
                [scale, 0.0],
                [0.0, scale],
                [scale, scale],
            ));
        }
        for invalid in [0.0, f64::NAN, f64::INFINITY] {
            assert!(!super::line_carrier_matches(
                [0.0, 0.0],
                [invalid, 0.0],
                [0.0, 0.0],
                [1.0, 0.0],
            ));
        }
    }
    #[test]
    fn audit_regression_distant_parallel_segment_is_not_on_carrier() {
        for origin in [[0., 0.], [1e12, 0.]] {
            assert!(!super::line_carrier_matches(
                origin,
                [1., 0.],
                [1e12, 1.],
                [1e12 + 1., 1.]
            ));
            assert!(super::line_carrier_matches(
                origin,
                [1., 0.],
                [1e12, 0.],
                [1e12 + 1., 0.]
            ));
        }
    }
    #[test]
    fn audit_regression_distant_oblique_point_keeps_stored_direction_ratio() {
        assert!(super::line_carrier_matches(
            [0., 0.],
            [1., 12.],
            [1e12, 12e12],
            [1e12 + 1., 12e12 + 12.]
        ));
        assert!(!super::line_carrier_matches(
            [0., 0.],
            [1., 12.],
            [1e12, 12e12 + 1.],
            [1e12 + 1., 12e12 + 13.]
        ));
    }

    fn face_placement(
        header: &PmDcContentHeader,
        transform_index: u32,
        ordinal: u32,
    ) -> Located<FacePlacementPayload> {
        Located::new(
            FacePlacementPayload {
                save_version_major: 22,
                header: header.clone(),
                transform: PmDcReference::new(transform_index, false)
                    .expect("test reference index fits 31 bits"),
            },
            crate::record_identity::RecordTypeId::from_bytes(FACE_PLACEMENT_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            ordinal,
        )
    }

    mod amdc;
    mod axis_distance;
    pub(crate) mod block;
    mod block_splines;
    mod box_member;
    mod carrier_conflict;
    mod circle_center;
    mod circle_parameter;
    mod construction_flags;
    mod degenerate_line;
    mod group_member;
    mod horizontal_vertical_distance;
    mod member_curve;
    mod native_fallback;
    mod non_geometric;
    mod pattern;
    mod point_tail_projection;
    mod projection_link;
    mod solver_hint;
    mod spline_point;
    mod text_member;
}
