// SPDX-License-Identifier: Apache-2.0
//! Isolated `ON_Brep` parsing and semantic validation.
//!
//! Stops at a validated native representation; no topology IDs or IR carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::topology::edge_balance::SenseUses;
use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::{NonNegativeReal, PositiveReal};

use crate::chunks::{
    chunk_at, finish_anonymous_chunk, finish_anonymous_direct_chunk, ArchiveVersion, BoundedReader,
    Chunk,
};
use crate::class_wrapper::{
    parse_class_wrapper, parse_class_wrapper_with_userdata, userdata_records, ClassUserdata,
    UserdataDescriptor, UserdataSource,
};
use crate::curves::DecodedGeometry;
use crate::geometry_error::error;
use crate::geometry_error::GeometryError;
use crate::settings::{bbox, interval, BoundingBox, CoordinateLane, Interval, Point3};
use crate::wire::{uuid, Uuid};

pub(crate) const ON_BREP: Uuid = Uuid::from_canonical([
    0x60, 0xb5, 0xdb, 0xc5, 0xe6, 0x60, 0x11, 0xd3, 0xbf, 0xe4, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
pub(crate) const V5_BREP_REGION_TOPOLOGY_USERDATA: Uuid = Uuid::from_canonical([
    0x7f, 0xe2, 0x3d, 0x63, 0xe5, 0x36, 0x43, 0xf1, 0x98, 0xe2, 0xc8, 0x07, 0xa2, 0x62, 0x5a, 0xff,
]);
const OPENNURBS4: Uuid = Uuid::from_canonical([
    0x17, 0xb3, 0xec, 0xda, 0x17, 0xba, 0x4e, 0x45, 0x9e, 0x67, 0xa2, 0xb8, 0xd9, 0xbe, 0x52, 0x0d,
]);
const LEGACY_TRIMMED_SURFACE: Uuid = Uuid::from_canonical([
    0x07, 0x05, 0xfd, 0xef, 0x3e, 0x2a, 0x11, 0xd4, 0x80, 0x0e, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const LEGACY_BREP: Uuid = Uuid::from_canonical([
    0x2d, 0x4c, 0xfe, 0xdb, 0x3e, 0x2a, 0x11, 0xd4, 0x80, 0x0e, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0,
]);
const TL_BREP: Uuid = Uuid::from_canonical([
    0xf0, 0x6f, 0xc2, 0x43, 0xa3, 0x2a, 0x46, 0x08, 0x9d, 0xd8, 0xa7, 0xd2, 0xc4, 0xce, 0x2a, 0x36,
]);
// resource-cap: MAX_BREP_ITEMS = 2
const MAX_BREP_ITEMS: usize = 1 << 20;
const ON_UNSET_VALUE: f64 = -1.234_321_012_343_21e308;
const ON_UNSET_POSITIVE_VALUE: f64 = -ON_UNSET_VALUE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BrepTolerance {
    Unset,
    NonNegative(NonNegativeReal),
}

impl BrepTolerance {
    pub(crate) fn new(value: f64) -> Option<Self> {
        if value == ON_UNSET_VALUE || value == ON_UNSET_POSITIVE_VALUE {
            Some(Self::Unset)
        } else {
            NonNegativeReal::new(value).map(Self::NonNegative)
        }
    }

    pub(crate) fn positive(self) -> Option<PositiveReal> {
        match self {
            Self::NonNegative(value) => value.positive(),
            Self::Unset => None,
        }
    }

    pub(crate) fn fit(self) -> Option<cadmpeg_ir::geometry::legacy_cache::FitTolerance> {
        match self {
            Self::NonNegative(value) => value
                .positive()
                .map(|_| cadmpeg_ir::geometry::legacy_cache::FitTolerance::from(value)),
            Self::Unset => None,
        }
    }
}
const ON_BREP_FACE_SIDE: Uuid = Uuid::from_canonical([
    0x30, 0x93, 0x03, 0x70, 0x0d, 0x5b, 0x4e, 0xe4, 0x80, 0x83, 0xbd, 0x63, 0x5c, 0x73, 0x98, 0xa4,
]);
const ON_BREP_REGION: Uuid = Uuid::from_canonical([
    0xca, 0x7a, 0x00, 0x92, 0x7e, 0xe6, 0x4f, 0x99, 0xb9, 0xd2, 0xe1, 0xd6, 0xaa, 0x79, 0x8a, 0xa1,
]);
type RegionRead = (
    Vec<RawBrepFaceSide>,
    Vec<RawBrepRegion>,
    Option<Range<usize>>,
    bool,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawBrepBaseType {
    Curve,
    Surface,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawBrepChild {
    pub(crate) class_uuid: Uuid,
    pub(crate) class_data_range: Range<usize>,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone)]
pub(crate) enum RawBrepCarrier {
    Object(RawBrepChild),
    Decoded(DecodedGeometry),
}

impl RawBrepCarrier {
    fn base_type(&self) -> RawBrepBaseType {
        match self {
            Self::Object(child) if crate::curves::curve_class(child.class_uuid) => {
                RawBrepBaseType::Curve
            }
            Self::Object(child) if crate::curves::surface_class(child.class_uuid) => {
                RawBrepBaseType::Surface
            }
            Self::Decoded(DecodedGeometry::Curve { .. }) => RawBrepBaseType::Curve,
            Self::Decoded(DecodedGeometry::Surface { .. }) => RawBrepBaseType::Surface,
            Self::Object(_) | Self::Decoded(_) => RawBrepBaseType::Other,
        }
    }

    pub(crate) fn decode_in(
        &self,
        ctx: &DecodeContext<'_>,
        data: &[u8],
        space: crate::curves::CurveSpace,
        archive: ArchiveVersion,
    ) -> Result<Cow<'_, DecodedGeometry>, GeometryError> {
        match self {
            Self::Object(child) => crate::curves::decode(
                ctx,
                data,
                child.class_uuid,
                child.class_data_range.clone(),
                space,
                archive,
            )
            .map(Cow::Owned),
            Self::Decoded(geometry) => Ok(Cow::Borrowed(geometry)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepVertex {
    pub(crate) index: i32,
    pub(crate) point: CoordinateLane<3>,
    pub(crate) edges: Vec<i32>,
    pub(crate) tolerance: f64,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepEdge {
    pub(crate) index: i32,
    pub(crate) curve: i32,
    pub(crate) proxy_reversed: bool,
    pub(crate) proxy_domain: Interval,
    pub(crate) vertices: [i32; 2],
    pub(crate) trims: Vec<i32>,
    pub(crate) tolerance: f64,
    pub(crate) domain: Interval,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawTrimKind {
    Unknown,
    Boundary,
    Mated,
    Seam,
    Singular,
    CurveOnSurface,
    PointOnSurface,
    Slit,
}

impl RawTrimKind {
    fn parse(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Unknown,
            1 => Self::Boundary,
            2 => Self::Mated,
            3 => Self::Seam,
            4 => Self::Singular,
            5 => Self::CurveOnSurface,
            6 => Self::PointOnSurface,
            7 => Self::Slit,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawTrimIso {
    None,
    X,
    Y,
    West,
    South,
    East,
    North,
}

impl RawTrimIso {
    fn parse(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::X,
            2 => Self::Y,
            3 => Self::West,
            4 => Self::South,
            5 => Self::East,
            6 => Self::North,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawLoopKind {
    Unknown,
    Outer,
    Inner,
    Slit,
    CurveOnSurface,
    PointOnSurface,
}

impl RawLoopKind {
    fn parse(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Unknown,
            1 => Self::Outer,
            2 => Self::Inner,
            3 => Self::Slit,
            4 => Self::CurveOnSurface,
            5 => Self::PointOnSurface,
            _ => return None,
        })
    }

    pub(crate) fn from_boundary_type(value: i32) -> Option<Self> {
        Some(match value {
            -1 => Self::Slit,
            0 => Self::Outer,
            1 => Self::Inner,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepTrim {
    pub(crate) index: i32,
    pub(crate) curve: Option<i32>,
    pub(crate) proxy_domain: Interval,
    pub(crate) edge: Option<i32>,
    pub(crate) vertices: [i32; 2],
    pub(crate) reversed_3d: bool,
    pub(crate) trim_type: RawTrimKind,
    pub(crate) iso: RawTrimIso,
    pub(crate) loop_index: i32,
    pub(crate) tolerances: [f64; 2],
    pub(crate) domain: Interval,
    pub(crate) proxy_reversed: bool,
    pub(crate) reserved: Vec<u8>,
    pub(crate) legacy_tolerances: [f64; 2],
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepLoop {
    pub(crate) index: i32,
    pub(crate) trims: Vec<i32>,
    pub(crate) loop_type: RawLoopKind,
    pub(crate) face: i32,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepFace {
    pub(crate) index: i32,
    pub(crate) loops: Vec<i32>,
    pub(crate) surface: i32,
    pub(crate) reversed_surface: bool,
    pub(crate) material_channel: i32,
    pub(crate) uuid: Option<Uuid>,
    pub(crate) color: Option<[u8; 4]>,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawBrepMesh {
    pub(crate) mesh: RawBrepChild,
    pub(crate) userdata: Vec<UserdataDescriptor>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepFaceSide {
    pub(crate) index: i32,
    pub(crate) region: i32,
    pub(crate) face: i32,
    pub(crate) direction: i32,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawBrepRegion {
    pub(crate) region_type: i32,
    pub(crate) sides: Vec<i32>,
    pub(crate) bounds: BoundingBox,
    pub(crate) source_range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolidState {
    Unset,
    OutwardNormals,
    InwardNormals,
    /// A cache value only: `ON_Brep::Read` discards it and derives the state
    /// from the topology.
    NotSolid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RawSolidFlag {
    #[default]
    Unstamped,
    Known(SolidState),
    OutOfRange(i32),
}

impl RawSolidFlag {
    fn parse(value: i32) -> Self {
        match value {
            0 => Self::Known(SolidState::Unset),
            1 => Self::Known(SolidState::OutwardNormals),
            2 => Self::Known(SolidState::InwardNormals),
            3 => Self::Known(SolidState::NotSolid),
            other => Self::OutOfRange(other),
        }
    }

    fn stored(self) -> Option<i32> {
        match self {
            Self::Unstamped => None,
            Self::Known(SolidState::Unset) => Some(0),
            Self::Known(SolidState::OutwardNormals) => Some(1),
            Self::Known(SolidState::InwardNormals) => Some(2),
            Self::Known(SolidState::NotSolid) => Some(3),
            Self::OutOfRange(value) => Some(value),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RawBrep {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) c2: Vec<Option<RawBrepCarrier>>,
    pub(crate) c3: Vec<Option<RawBrepCarrier>>,
    pub(crate) surfaces: Vec<Option<RawBrepCarrier>>,
    pub(crate) vertices: Vec<RawBrepVertex>,
    pub(crate) edges: Vec<RawBrepEdge>,
    pub(crate) trims: Vec<RawBrepTrim>,
    pub(crate) loops: Vec<RawBrepLoop>,
    pub(crate) faces: Vec<RawBrepFace>,
    pub(crate) render_meshes: Vec<Option<RawBrepMesh>>,
    pub(crate) analysis_meshes: Vec<Option<RawBrepMesh>>,
    pub(crate) is_solid: RawSolidFlag,
    pub(crate) face_sides: Vec<RawBrepFaceSide>,
    pub(crate) regions: Vec<RawBrepRegion>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedVertex {
    pub(crate) edges: Vec<usize>,
    pub(crate) tolerance: BrepTolerance,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedEdge {
    pub(crate) curve: usize,
    pub(crate) vertices: [usize; 2],
    pub(crate) trims: Vec<usize>,
    pub(crate) tolerance: BrepTolerance,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedTrim {
    pub(crate) curve: Option<usize>,
    pub(crate) edge: Option<usize>,
    pub(crate) vertices: [usize; 2],
    pub(crate) loop_index: usize,
    pub(crate) parameter_tolerance: BrepTolerance,
    pub(crate) model_tolerance: BrepTolerance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedLoop {
    pub(crate) trims: Vec<usize>,
    pub(crate) face: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedFace {
    pub(crate) surface: usize,
    pub(crate) loops: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedFaceSide {
    pub(crate) face: usize,
    pub(crate) region: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ResolvedBrep {
    pub(crate) vertices: Vec<ResolvedVertex>,
    pub(crate) edges: Vec<ResolvedEdge>,
    pub(crate) trims: Vec<ResolvedTrim>,
    pub(crate) loops: Vec<ResolvedLoop>,
    pub(crate) faces: Vec<ResolvedFace>,
    pub(crate) face_sides: Vec<ResolvedFaceSide>,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedRawBrep {
    raw: RawBrep,
    resolved: ResolvedBrep,
    warnings: Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrepBodyKind {
    Solid,
    Sheet,
}

impl ValidatedRawBrep {
    pub(crate) fn try_new(mut raw: RawBrep) -> Result<Self, GeometryError> {
        let (resolved, warnings) = Self::validate(&mut raw)?;
        Ok(Self {
            raw,
            resolved,
            warnings,
        })
    }

    fn validate(raw: &mut RawBrep) -> Result<(ResolvedBrep, Diagnostics), GeometryError> {
        let mut warnings = Diagnostics::new();
        for (label, mismatch) in [
            (
                "vertex",
                positions_drifted(&raw.vertices, |value| value.index),
            ),
            ("edge", positions_drifted(&raw.edges, |value| value.index)),
            ("trim", positions_drifted(&raw.trims, |value| value.index)),
            ("loop", positions_drifted(&raw.loops, |value| value.index)),
            ("face", positions_drifted(&raw.faces, |value| value.index)),
            (
                "region face-side",
                positions_drifted(&raw.face_sides, |value| value.index),
            ),
        ] {
            if mismatch {
                warnings.push_coded(
                    crate::loss::RhinoLossCode::RedundantFieldRepaired,
                    format_args!(
                "redundant Brep {label} positional index mismatch; serialized array order used"
                                ),
                );
            }
        }
        let mut resolved = ResolvedBrep {
            vertices: Vec::new(),
            edges: Vec::new(),
            trims: Vec::new(),
            loops: Vec::new(),
            faces: Vec::new(),
            face_sides: Vec::new(),
        };
        for vertex in &raw.vertices {
            if !vertex.point.iter().all(|coordinate| coordinate.is_finite()) {
                return Err(error(
                    vertex.source_range.start,
                    "Brep vertex has no finite position",
                ));
            }
            let edges = slots(&vertex.edges, raw.edges.len(), "vertex edge")?;
            let tolerance = finite_tolerance(vertex.tolerance, "vertex tolerance")?;
            resolved.vertices.push(ResolvedVertex { edges, tolerance });
        }
        for (index, edge) in raw.edges.iter().enumerate() {
            let Some(curve) = child_slot(&raw.c3, edge.curve, RawBrepBaseType::Curve) else {
                return Err(error(
                    edge.source_range.start,
                    "edge C3 reference is invalid",
                ));
            };
            let vertices = slot_pair(edge.vertices, raw.vertices.len(), "edge vertex")?;
            let trims = slots(&edge.trims, raw.trims.len(), "edge trim")?;
            unique(&edge.trims, "edge trim")?;
            ordered_interval(edge.proxy_domain, "edge proxy domain")?;
            ordered_interval(edge.domain, "edge domain")?;
            let tolerance = finite_tolerance(edge.tolerance, "edge tolerance")?;
            for trim in &trims {
                if position(raw.trims[*trim].edge) != Some(index) {
                    return Err(error(
                        edge.source_range.start,
                        "edge/trim reciprocity mismatch",
                    ));
                }
            }
            resolved.edges.push(ResolvedEdge {
                curve,
                vertices,
                trims,
                tolerance,
            });
        }
        let mut listed_trims = vec![false; raw.trims.len()];
        for (i, parent) in raw.loops.iter().enumerate() {
            for &child in &parent.trims {
                if let Some(t) = position(Some(child)).filter(|&t| t < raw.trims.len()) {
                    listed_trims[t] |= position(Some(raw.trims[t].loop_index)) == Some(i);
                }
            }
        }
        let mut listed_loops = vec![false; raw.loops.len()];
        for (i, parent) in raw.faces.iter().enumerate() {
            for &child in &parent.loops {
                if let Some(l) = position(Some(child)).filter(|&l| l < raw.loops.len()) {
                    listed_loops[l] |= position(Some(raw.loops[l].face)) == Some(i);
                }
            }
        }
        for (trim_index, trim) in raw.trims.iter().enumerate() {
            let curve = if trim.trim_type == RawTrimKind::PointOnSurface {
                if trim.curve.is_some() {
                    return Err(error(
                        trim.source_range.start,
                        "point-on-surface trim must not require C2",
                    ));
                }
                None
            } else {
                let Some(curve) = trim
                    .curve
                    .and_then(|curve| child_slot(&raw.c2, curve, RawBrepBaseType::Curve))
                else {
                    return Err(error(
                        trim.source_range.start,
                        "trim C2 reference is invalid",
                    ));
                };
                Some(curve)
            };
            let vertices = slot_pair(trim.vertices, raw.vertices.len(), "trim vertex")?;
            let loop_index = slot(trim.loop_index, raw.loops.len(), "trim loop")?;
            if !listed_trims[trim_index] {
                return Err(error(
                    trim.source_range.start,
                    "trim/loop reciprocity mismatch",
                ));
            }
            ordered_interval(trim.proxy_domain, "trim proxy domain")?;
            ordered_interval(trim.domain, "trim domain")?;
            let [parameter_tolerance, _] = finite_tolerances(trim.tolerances, "trim tolerance")?;
            let [_, model_tolerance] = finite_tolerances(trim.legacy_tolerances, "trim tolerance")?;
            let edge = if matches!(
                trim.trim_type,
                RawTrimKind::Singular | RawTrimKind::PointOnSurface
            ) {
                if trim.edge.is_some() || trim.vertices[0] != trim.vertices[1] {
                    return Err(error(
                        trim.source_range.start,
                        "singular trim endpoints are invalid",
                    ));
                }
                None
            } else {
                let Some(edge) = trim.edge else {
                    return Err(error(
                        trim.source_range.start,
                        "trim edge reference is out of range",
                    ));
                };
                Some(slot(edge, raw.edges.len(), "trim edge")?)
            };
            resolved.trims.push(ResolvedTrim {
                curve,
                edge,
                vertices,
                loop_index,
                parameter_tolerance,
                model_tolerance,
            });
        }
        validate_edge_incidences(raw, &resolved)?;
        for (index, vertex) in resolved.vertices.iter().enumerate() {
            for edge in &vertex.edges {
                if !resolved.edges[*edge].vertices.contains(&index) {
                    return Err(error(
                        raw.vertices[index].source_range.start,
                        "vertex/edge reciprocity mismatch",
                    ));
                }
            }
        }
        for (index, loop_record) in raw.loops.iter().enumerate() {
            let trims = slots(&loop_record.trims, raw.trims.len(), "loop trim")?;
            unique(&loop_record.trims, "loop trim")?;
            let face = slot(loop_record.face, raw.faces.len(), "loop face")?;
            if !listed_loops[index] {
                return Err(error(
                    loop_record.source_range.start,
                    "loop/face reciprocity mismatch",
                ));
            }
            if loop_record.loop_type == RawLoopKind::Outer
                && position(raw.faces[face].loops.first().copied()) != Some(index)
            {
                return Err(error(
                    loop_record.source_range.start,
                    "outer loop is not first",
                ));
            }
            resolved.loops.push(ResolvedLoop { trims, face });
        }
        for (index, face) in raw.faces.iter().enumerate() {
            let Some(surface) = child_slot(&raw.surfaces, face.surface, RawBrepBaseType::Surface)
            else {
                return Err(error(
                    face.source_range.start,
                    "face surface reference is invalid",
                ));
            };
            let loops = slots(&face.loops, raw.loops.len(), "face loop")?;
            unique(&face.loops, "face loop")?;
            let Some(outer) = loops.first() else {
                return Err(error(face.source_range.start, "face has no loops"));
            };
            let unspecified = || {
                loops
                    .iter()
                    .all(|index| raw.loops[*index].loop_type == RawLoopKind::Slit)
            };
            if raw.loops[*outer].loop_type != RawLoopKind::Outer && !unspecified() {
                return Err(error(
                    face.source_range.start,
                    "face first loop is not outer",
                ));
            }
            for loop_index in loops.iter().skip(1) {
                let loop_type = raw.loops[*loop_index].loop_type;
                if matches!(loop_type, RawLoopKind::Unknown | RawLoopKind::Outer) {
                    return Err(error(
                        face.source_range.start,
                        "face boundary loop convention is invalid",
                    ));
                }
            }
            for loop_index in &loops {
                if resolved.loops[*loop_index].face != index {
                    return Err(error(
                        face.source_range.start,
                        "face/loop reciprocity mismatch",
                    ));
                }
            }
            resolved.faces.push(ResolvedFace { surface, loops });
        }
        validate_rings(raw, &resolved)?;
        if !raw.face_sides.is_empty() || !raw.regions.is_empty() {
            if let Some(face_sides) = warnings.optional(
                validate_regions(raw),
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                "invalid optional Brep region topology discarded",
            )? {
                resolved.face_sides = face_sides;
            } else {
                raw.face_sides.clear();
                raw.regions.clear();
            }
        }
        for face in &mut raw.faces {
            if face.material_channel < 0 {
                face.material_channel = 0;
            }
        }
        Ok((resolved, warnings))
    }

    pub(crate) fn resolved(&self) -> &ResolvedBrep {
        &self.resolved
    }

    pub(crate) fn raw(&self) -> &RawBrep {
        &self.raw
    }

    pub(crate) fn warnings(&self) -> &Diagnostics {
        &self.warnings
    }

    pub(crate) fn body_kind(
        &self,
        writer_version: Option<i64>,
    ) -> (BrepBodyKind, Option<cadmpeg_ir::report::loss::LossNote>) {
        body_kind(&self.raw, &self.resolved, writer_version)
    }
}

fn body_kind(
    raw: &RawBrep,
    resolved: &ResolvedBrep,
    writer_version: Option<i64>,
) -> (BrepBodyKind, Option<cadmpeg_ir::report::loss::LossNote>) {
    let mut counts = vec![0_usize; resolved.edges.len()];
    for edge in resolved.trims.iter().filter_map(|t| t.edge) {
        if let Some(next) = counts[edge].checked_add(1) {
            counts[edge] = next;
        }
    }
    let closed = !raw.faces.is_empty() && counts.into_iter().all(SenseUses::twice);
    let kind = serialized_body_kind(raw.is_solid, writer_version, closed);
    let loss = if body_kind_rests_on_missing_stamp(raw.is_solid, writer_version, closed) {
        let code = crate::loss::RhinoLossCode::TopologyBodyKindGaugeSubstituted;
        Some(match raw.is_solid.stored() {
            Some(stored) => code.note(format_args!("Brep body kind gauge substituted: stored solid flag {stored} was trusted over the closed-shell gauge because the writer-version stamp is absent")),
            None => code.note(format_args!("Brep body kind gauge substituted: stored solid flag absent was trusted over the closed-shell gauge because the writer-version stamp is absent")),
        })
    } else {
        None
    };
    (kind, loss)
}

/// Cutoff for trusting a serialized Brep `m_is_solid` cache (2 October 2002).
///
/// `OpenNURBS` checks `ArchiveOpenNURBSVersion() < 20021002` (eight digits),
/// which is always false for nine-digit `YYYYMMDDn` stamps (`>= 200012210`).
/// This codec deliberately uses the nine-digit date cutoff `200210020` so
/// pre-2-October-2002 caches fall back to the closed-shell topology gauge.
const SOLID_FLAG_WRITER_VERSION: i64 = 200_210_020;

fn body_kind_rests_on_missing_stamp(
    is_solid: RawSolidFlag,
    writer_version: Option<i64>,
    closed: bool,
) -> bool {
    let Some(before_cutoff) = SOLID_FLAG_WRITER_VERSION.checked_sub(1) else {
        return false;
    };
    writer_version.is_none()
        && serialized_body_kind(is_solid, None, closed)
            != serialized_body_kind(is_solid, Some(before_cutoff), closed)
}

fn serialized_body_kind(
    is_solid: RawSolidFlag,
    writer_version: Option<i64>,
    closed: bool,
) -> BrepBodyKind {
    let trusted = writer_version.is_none_or(|version| version >= SOLID_FLAG_WRITER_VERSION);
    let shell_gauge = if closed {
        BrepBodyKind::Solid
    } else {
        BrepBodyKind::Sheet
    };
    match is_solid {
        RawSolidFlag::Known(state) if trusted => match state {
            SolidState::OutwardNormals | SolidState::InwardNormals => BrepBodyKind::Solid,
            SolidState::Unset | SolidState::NotSolid => shell_gauge,
        },
        RawSolidFlag::Known(_) | RawSolidFlag::Unstamped | RawSolidFlag::OutOfRange(_) => {
            shell_gauge
        }
    }
}

#[derive(Debug)]
pub(crate) enum BrepParse {
    Valid(ValidatedRawBrep),
    SemanticInvalid {
        raw: RawBrep,
        error: GeometryError,
        warnings: Diagnostics,
    },
}

impl BrepParse {
    fn validated(mut raw: RawBrep, warnings: Diagnostics) -> Result<Self, GeometryError> {
        match crate::loss::admit_non_resource(ValidatedRawBrep::validate(&mut raw))? {
            Ok((resolved, mut validation_warnings)) => {
                validation_warnings.prepend(warnings);
                Ok(Self::Valid(ValidatedRawBrep {
                    raw,
                    resolved,
                    warnings: validation_warnings,
                }))
            }
            Err(error) => Ok(Self::SemanticInvalid {
                raw,
                error,
                warnings,
            }),
        }
    }
}

pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    userdata: &[UserdataDescriptor],
) -> Result<BrepParse, GeometryError> {
    let mut reader = BoundedReader::new(bytes, range.start, range.end)?;
    let version_offset = reader.position();
    let version = reader.u8()?;
    if version >> 4 == 2 {
        return parse_legacy_major2(ctx, bytes, archive, version, reader);
    }
    if version >> 4 != 3 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported ON_Brep major",
        ));
    }
    let minor = version & 0x0f;
    let mut warnings = Diagnostics::new();
    let mut losses = Vec::new();
    let c2 = read_children(bytes, &mut reader, archive, &mut warnings)?;
    let c3 = read_children(bytes, &mut reader, archive, &mut warnings)?;
    let surfaces = read_children(bytes, &mut reader, archive, &mut warnings)?;
    let (vertices, _) = read_vertices(bytes, &mut reader, archive, &mut warnings)?;
    let (edges, _) = read_edges(
        bytes,
        &mut reader,
        archive,
        writer_version,
        &mut warnings,
        &mut losses,
    )?;
    let (trims, _) = read_trims(
        bytes,
        &mut reader,
        archive,
        writer_version,
        &mut warnings,
        &mut losses,
    )?;
    let (loops, _) = read_loops(bytes, &mut reader, archive, &mut warnings)?;
    let (faces, _) = read_faces(bytes, &mut reader, archive, &mut warnings)?;
    let _bounds = bbox(&mut reader)?;
    let (render_meshes, analysis_meshes) = if minor >= 1 {
        let (render, _) =
            read_mesh_sides(ctx, bytes, &mut reader, archive, faces.len(), &mut warnings)?;
        let (analysis, _) =
            read_mesh_sides(ctx, bytes, &mut reader, archive, faces.len(), &mut warnings)?;
        (render, analysis)
    } else {
        (Vec::new(), Vec::new())
    };
    let is_solid = if minor >= 2 {
        let flag = RawSolidFlag::parse(reader.i32()?);
        if let RawSolidFlag::OutOfRange(value) = flag {
            warnings.push_coded(
                crate::loss::RhinoLossCode::EnumerationValueDegraded,
                format_args!("invalid Brep is_solid value {value}; retained for native fidelity"),
            );
        }
        flag
    } else {
        RawSolidFlag::Unstamped
    };
    let (mut face_sides, mut regions, _, inline_region_loaded) = if minor >= 3 {
        read_regions(bytes, &mut reader, archive, faces.len(), &mut warnings)?
    } else {
        (Vec::new(), Vec::new(), None, false)
    };
    if !inline_region_loaded {
        if let Some(note) = crate::class_wrapper::repeated_userdata(
            userdata,
            V5_BREP_REGION_TOPOLOGY_USERDATA,
            UserdataSource::StatedOrNone(OPENNURBS4),
            "Brep object",
            "first serialized record wins",
        ) {
            losses.push(note);
        }
        if let Some(extra) = userdata_records(
            userdata,
            V5_BREP_REGION_TOPOLOGY_USERDATA,
            V5_BREP_REGION_TOPOLOGY_USERDATA,
            UserdataSource::StatedOrNone(OPENNURBS4),
        )
        .next()
        {
            let parsed =
                read_region_topology_userdata(bytes, extra, archive, faces.len(), &mut warnings);
            if let Some((sides, topology_regions, _, _)) = warnings.optional(
                parsed,
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                "invalid optional Brep region topology discarded",
            )? {
                face_sides = sides;
                regions = topology_regions;
            }
        }
    }
    let skipped = reader.skip_remaining()?;
    if skipped != 0 {
        warnings.push(format_args!("ON_Brep skipped {skipped} trailing bytes"));
    }
    BrepParse::validated(
        RawBrep {
            losses,
            c2,
            c3,
            surfaces,
            vertices,
            edges,
            trims,
            loops,
            faces,
            render_meshes,
            analysis_meshes,
            is_solid,
            face_sides,
            regions,
        },
        warnings,
    )
}

#[derive(Clone)]
pub(crate) struct LegacyEdgeCurve {
    pub(crate) offset: usize,
    pub(crate) domain: Interval,
    pub(crate) endpoints: [[f64; 3]; 2],
}

struct LegacyVertex {
    vertex: RawBrepVertex,
    point_sum: [f64; 3],
    point_scale: [f64; 3],
    point_count: usize,
}

impl LegacyVertex {
    fn mean_point(&self) -> Option<[f64; 3]> {
        let mut point = [0.0; 3];
        for (axis, coordinate) in point.iter_mut().enumerate() {
            *coordinate =
                scaled_mean(self.point_sum[axis], self.point_count)? * self.point_scale[axis];
        }
        Some(point)
    }

    fn into_vertex(mut self) -> Option<RawBrepVertex> {
        let point = if self.point_count == 0 {
            [f64::NAN; 3]
        } else {
            self.mean_point()?
        };
        self.vertex.point = CoordinateLane::Derived(point);
        Some(self.vertex)
    }

    fn add_point(&mut self, point: [f64; 3]) {
        for (axis, value) in point.into_iter().enumerate() {
            let scale = self.point_scale[axis].max(value.abs());
            if scale > 0.0 {
                self.point_sum[axis] =
                    self.point_sum[axis] * (self.point_scale[axis] / scale) + value / scale;
                self.point_scale[axis] = scale;
            }
        }
        if let Some(next) = self.point_count.checked_add(1) {
            self.point_count = next;
        }
    }
}

/// Answer the mean of the endpoint coordinates `add_point` divided by the
/// largest magnitude among them.
///
/// Every scaled coordinate lies in `[-1, 1]`, so the exact mean does too.
/// `add_point` rounds twice per endpoint, once rescaling the running sum and
/// once adding the new coordinate, and the division here rounds once more, so
/// the computed mean can leave the interval by `2 * count * f64::EPSILON` and
/// no more. Only that excess is mapped onto the interval end. A mean beyond it
/// does not come from that rounding: the scaled sum no longer states the
/// endpoints that were read, and it is refused. A non-finite coordinate
/// carries through to the point, where the Brep validator owns it.
fn scaled_mean(sum: f64, count: usize) -> Option<f64> {
    let mean = sum / cadmpeg_core::convert::f64_from_index(count)?;
    if mean.abs() > 1.0 + 2.0 * cadmpeg_core::convert::f64_from_index(count)? * f64::EPSILON {
        return None;
    }
    if mean < -1.0 {
        return Some(-1.0);
    }
    if mean > 1.0 {
        return Some(1.0);
    }
    Some(mean)
}

fn parse_legacy_major2(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    archive: ArchiveVersion,
    version: u8,
    mut reader: BoundedReader<'_>,
) -> Result<BrepParse, GeometryError> {
    let minor = version & 0x0f;
    let face_count = count(&mut reader, MAX_BREP_ITEMS)?;
    let edge_count = count(&mut reader, MAX_BREP_ITEMS)?;
    let loop_count = count(&mut reader, MAX_BREP_ITEMS)?;
    let trim_count = count(&mut reader, MAX_BREP_ITEMS)?;
    if face_count == 0 || edge_count == 0 || loop_count == 0 || trim_count == 0 {
        return Err(error(
            reader.position(),
            "legacy Brep major-2 arrays must be nonempty",
        ));
    }
    let _outer_flag = reader.i32()?;
    let _bounds = bbox(&mut reader)?;

    let mut c2 = Vec::new();
    let mut c2_domains = Vec::new();
    for _ in 0..trim_count {
        let curve_range = crate::curves::consume_legacy_polycurve(
            ctx,
            bytes,
            &mut reader,
            crate::curves::CurveSpace::Parameter2d,
            archive,
        )?;
        let decoded = crate::curves::decode(
            ctx,
            bytes,
            crate::curves::POLYCURVE,
            curve_range.clone(),
            crate::curves::CurveSpace::Parameter2d,
            archive,
        )?;
        let (domain, _) = legacy_curve_shape(&decoded, curve_range.start)?;
        c2_domains.push(domain);
        c2.push(Some(polycurve_carrier(curve_range)));
    }

    let mut c3 = Vec::new();
    let mut edge_curves = Vec::new();
    for _ in 0..edge_count {
        let curve_range = crate::curves::consume_legacy_polycurve(
            ctx,
            bytes,
            &mut reader,
            crate::curves::CurveSpace::Model(crate::settings::MillimeterScale::IDENTITY),
            archive,
        )?;
        let decoded = crate::curves::decode(
            ctx,
            bytes,
            crate::curves::POLYCURVE,
            curve_range.clone(),
            crate::curves::CurveSpace::Model(crate::settings::MillimeterScale::IDENTITY),
            archive,
        )?;
        let (domain, endpoints) = legacy_curve_shape(&decoded, curve_range.start)?;
        edge_curves.push(LegacyEdgeCurve {
            offset: curve_range.start,
            domain,
            endpoints,
        });
        c3.push(Some(polycurve_carrier(curve_range)));
    }

    let mut surfaces = Vec::new();
    for _ in 0..face_count {
        let start = reader.position();
        let _surface = crate::surfaces::read_nurbs_surface_prefix(
            &mut reader,
            crate::settings::MillimeterScale::IDENTITY,
        )?;
        let surface_range = start..reader.position();
        surfaces.push(Some(RawBrepCarrier::Object(RawBrepChild {
            class_uuid: crate::surfaces::NURBS_SURFACE,
            class_data_range: surface_range.clone(),
            source_range: surface_range,
        })));
    }

    let mut loops = Vec::new();
    let mut trims = Vec::new();
    let mut faces = Vec::new();
    let mut warnings = Diagnostics::new();
    for face_position in 0..face_count {
        let face_index = reader.i32()?;
        let _obsolete_material = reader.i32()?;
        let reversed_surface = reader.i32()?;
        let _face_type = reader.i32()?;
        let _face_bounds = bbox(&mut reader)?;
        let boundary_count = count(&mut reader, MAX_BREP_ITEMS)?;
        let mut face_loops = Vec::new();
        for _ in 0..boundary_count {
            let loop_source_start = reader.position();
            let loop_index = reader.i32()?;
            let boundary_type = reader.i32()?;
            let _loop_bounds = [reader.f64()?, reader.f64()?, reader.f64()?, reader.f64()?];
            let trim_in_loop = count(&mut reader, MAX_BREP_ITEMS)?;
            if trim_in_loop == 0 {
                return Err(error(reader.position(), "legacy Brep loop has no trims"));
            }
            let actual_loop_index = i32::try_from(loops.len())
                .map_err(|_| error(loop_source_start, "legacy Brep loop index overflow"))?;
            let loop_type =
                RawLoopKind::from_boundary_type(boundary_type).unwrap_or(RawLoopKind::Unknown);
            let mut loop_trim_indexes = Vec::new();
            for _ in 0..trim_in_loop {
                let trim_source_start = reader.position();
                let stored_trim_index = reader.i32()?;
                let _twin_index = reader.i32()?;
                let has_edge = reader.u8()?;
                let edge_index = reader.i32()?;
                let reversed_3d = reader.i32()?;
                let _gcon = reader.i32()?;
                let _mono = reader.i32()?;
                let tolerance_3d = reader.f64()?;
                let tolerance_2d = reader.f64()?;
                let trim_position = trims.len();
                let trim_index = i32::try_from(trim_position)
                    .map_err(|_| error(trim_source_start, "legacy Brep trim index overflow"))?;
                if stored_trim_index != trim_index {
                    warnings.push(format_args!(
                        "legacy Brep trim index {stored_trim_index} disagrees with array position {trim_index}"
                    ));
                }
                let edge = match position(Some(edge_index)).filter(|edge| *edge < edge_count) {
                    Some(_) => Some(edge_index),
                    None => {
                        if has_edge != 0 {
                            return Err(error(
                                trim_source_start,
                                "legacy Brep managed trim edge is out of range",
                            ));
                        }
                        None
                    }
                };
                let curve = trim_index;
                let domain = *c2_domains.get(trim_position).ok_or_else(|| {
                    error(trim_source_start, "legacy Brep C2 index is out of range")
                })?;
                trims.push(RawBrepTrim {
                    index: trim_index,
                    curve: Some(curve),
                    proxy_domain: domain,
                    edge,
                    vertices: [-1, -1],
                    reversed_3d: reversed_3d != 0,
                    trim_type: RawTrimKind::Unknown,
                    iso: RawTrimIso::None,
                    loop_index: actual_loop_index,
                    tolerances: [tolerance_2d, tolerance_2d],
                    domain,
                    proxy_reversed: false,
                    reserved: Vec::new(),
                    legacy_tolerances: [tolerance_2d, tolerance_3d],
                    source_range: trim_source_start..reader.position(),
                });
                loop_trim_indexes.push(trim_index);
            }
            loops.push(RawBrepLoop {
                index: loop_index,
                trims: loop_trim_indexes,
                loop_type,
                face: i32::try_from(face_position)
                    .map_err(|_| error(loop_source_start, "legacy Brep face index overflow"))?,
                source_range: loop_source_start..reader.position(),
            });
            face_loops.push(actual_loop_index);
        }
        faces.push(RawBrepFace {
            index: face_index,
            loops: face_loops,
            surface: i32::try_from(face_position)
                .map_err(|_| error(reader.position(), "legacy Brep surface index overflow"))?,
            reversed_surface: reversed_surface != 0,
            material_channel: 0,
            uuid: None,
            color: None,
            source_range: 0..0,
        });
    }
    if trims.len() != trim_count || loops.len() != loop_count {
        return Err(error(
            reader.position(),
            "legacy Brep topology counts do not match the header",
        ));
    }

    let topology_end = reader.position();
    let (render_meshes, _) =
        read_legacy_mesh_sides(ctx, &mut reader, archive, face_count, &mut warnings)?;
    let analysis_meshes = if minor >= 1 {
        read_legacy_mesh_sides(ctx, &mut reader, archive, face_count, &mut warnings)?.0
    } else {
        Vec::new()
    };
    let skipped = reader.skip_remaining()?;
    if skipped != 0 {
        warnings.push(format_args!(
            "legacy ON_Brep skipped {skipped} trailing bytes"
        ));
    }
    let mut raw = RawBrep {
        c2,
        c3,
        surfaces,
        trims,
        loops,
        faces,
        render_meshes,
        analysis_meshes,
        ..RawBrep::default()
    };
    legacy_topology(ctx, topology_end, &mut edge_curves, &mut raw, &mut warnings)?;
    BrepParse::validated(raw, warnings)
}

fn polycurve_carrier(range: Range<usize>) -> RawBrepCarrier {
    RawBrepCarrier::Object(RawBrepChild {
        class_uuid: crate::curves::POLYCURVE,
        class_data_range: range.clone(),
        source_range: range,
    })
}

/// Keeps the entries that `keep` admits and answers the new position of each.
pub(crate) fn compact<T>(
    values: &mut Vec<T>,
    keep: &[bool],
    offset: usize,
) -> Result<Vec<i32>, GeometryError> {
    let mut entry = keep.iter();
    values.retain(|_| entry.next().copied().unwrap_or(true));
    let mut next = 0_i32;
    keep.iter()
        .map(|kept| {
            let position = next;
            next = next
                .checked_add(i32::from(*kept))
                .ok_or_else(|| error(offset, "legacy Brep index overflow"))?;
            Ok(position)
        })
        .collect()
}

/// Gives up each face that no edge places: a face without boundary loops, with a
/// loop whose trims all have no edge, or with a seam or mated trim that has none.
/// The edges of such a face alone go with it. Trims and parameter curves, and faces and surfaces, share their
/// positions in the records without stored vertices.
fn drop_unplaced_faces(
    offset: usize,
    raw: &mut RawBrep,
    edge_curves: &mut Vec<LegacyEdgeCurve>,
    warnings: &mut Diagnostics,
) -> Result<(), GeometryError> {
    let placed = |boundary: &RawBrepLoop| {
        let trims = || {
            let records = boundary.trims.iter();
            records.filter_map(|trim| raw.trims.get(position(Some(*trim))?))
        };
        trims().any(|trim| trim.edge.is_some())
            && trims().all(|trim| {
                trim.edge.is_some()
                    || !matches!(trim.trim_type, RawTrimKind::Seam | RawTrimKind::Mated)
            })
    };
    let mut keep_faces = raw
        .faces
        .iter()
        .map(|face| !face.loops.is_empty())
        .collect::<Vec<_>>();
    for boundary in raw.loops.iter().filter(|boundary| !placed(boundary)) {
        if let Some(kept) = position(Some(boundary.face)).and_then(|face| keep_faces.get_mut(face))
        {
            *kept = false;
        }
    }
    if !keep_faces.contains(&false) {
        return Ok(());
    }
    if !keep_faces.contains(&true) {
        return Err(error(
            offset,
            "no face of the legacy Brep has edges that place it",
        ));
    }
    for (face, _) in keep_faces.iter().enumerate().filter(|(_, kept)| !**kept) {
        warnings.push_coded(
            crate::loss::RhinoLossCode::TopologyBrepFallback,
            format_args!("legacy Brep face {face} has no edge for its boundary or for a paired trim and was given up"),
        );
    }
    let kept_at = |keep: &[bool], index: i32| {
        position(Some(index))
            .and_then(|index| keep.get(index))
            .copied()
            .unwrap_or(true)
    };
    let keep_loops = raw
        .loops
        .iter()
        .map(|boundary| kept_at(&keep_faces, boundary.face))
        .collect::<Vec<_>>();
    let keep_trims = raw
        .trims
        .iter()
        .map(|trim| kept_at(&keep_loops, trim.loop_index))
        .collect::<Vec<_>>();
    let mut keep_edges = vec![true; edge_curves.len()];
    for keeping in [false, true] {
        for (trim, _) in raw
            .trims
            .iter()
            .zip(&keep_trims)
            .filter(|(_, kept)| **kept == keeping)
        {
            if let Some(kept) = position(trim.edge).and_then(|edge| keep_edges.get_mut(edge)) {
                *kept = keeping;
            }
        }
    }
    let faces = compact(&mut raw.faces, &keep_faces, offset)?;
    compact(&mut raw.surfaces, &keep_faces, offset)?;
    compact(&mut raw.render_meshes, &keep_faces, offset)?;
    compact(&mut raw.analysis_meshes, &keep_faces, offset)?;
    let loops = compact(&mut raw.loops, &keep_loops, offset)?;
    let trims = compact(&mut raw.trims, &keep_trims, offset)?;
    compact(&mut raw.c2, &keep_trims, offset)?;
    let edges = compact(edge_curves, &keep_edges, offset)?;
    compact(&mut raw.c3, &keep_edges, offset)?;
    let moved = |places: &[i32], index: &mut i32| {
        if let Some(place) = position(Some(*index)).and_then(|index| places.get(index)) {
            *index = *place;
        }
    };
    for (position, face) in (0..).zip(&mut raw.faces) {
        face.index = position;
        face.surface = position;
        face.loops.iter_mut().for_each(|index| moved(&loops, index));
    }
    for (position, boundary) in (0..).zip(&mut raw.loops) {
        boundary.index = position;
        moved(&faces, &mut boundary.face);
        boundary
            .trims
            .iter_mut()
            .for_each(|index| moved(&trims, index));
    }
    for (position, trim) in (0..).zip(&mut raw.trims) {
        trim.index = position;
        trim.curve = Some(position);
        moved(&loops, &mut trim.loop_index);
        if let Some(edge) = &mut trim.edge {
            moved(&edges, edge);
        }
    }
    Ok(())
}

/// Builds the vertices and edges of a record that stores neither, after the
/// faces that no edge places are given up.
pub(crate) fn legacy_topology(
    ctx: &DecodeContext<'_>,
    offset: usize,
    edge_curves: &mut Vec<LegacyEdgeCurve>,
    raw: &mut RawBrep,
    warnings: &mut Diagnostics,
) -> Result<(), GeometryError> {
    drop_unplaced_faces(offset, raw, edge_curves, warnings)?;
    let RawBrep {
        loops,
        trims,
        vertices: raw_vertices,
        edges: raw_edges,
        ..
    } = raw;
    let loops = loops.as_slice();
    let trims = trims.as_mut_slice();
    let edge_count = edge_curves.len();
    let mut edge_trim_indexes = ctx.alloc_filled(
        edge_count,
        Vec::<usize>::new(),
        "Rhino legacy Brep edge-trim groups",
    )?;
    for (trim_index, trim) in trims.iter().enumerate() {
        if let Some(edge_index) = position(trim.edge).filter(|index| *index < edge_count) {
            let group = &mut edge_trim_indexes[edge_index];

            group.push(trim_index);
        }
    }
    let endpoint_count = trims
        .len()
        .checked_mul(2)
        .ok_or_else(|| error(offset, "legacy Brep trim endpoint count overflow"))?;
    let mut endpoint_parent =
        ctx.alloc_filled(endpoint_count, 0usize, "Rhino legacy Brep endpoint parents")?;
    for (index, parent) in endpoint_parent.iter_mut().enumerate() {
        *parent = index;
    }
    for loop_record in loops {
        for (last, first) in loop_record
            .trims
            .iter()
            .zip(loop_record.trims.iter().cycle().skip(1))
        {
            let last = slot(*last, trims.len(), "legacy Brep loop trim")?;
            let first = slot(*first, trims.len(), "legacy Brep loop trim")?;
            disjoint_set::union(
                &mut endpoint_parent,
                legacy_trim_endpoint(last, 1, offset)?,
                legacy_trim_endpoint(first, 0, offset)?,
            );
        }
    }
    for (trim_index, trim) in trims.iter_mut().enumerate() {
        if trim.edge.is_none() {
            trim.trim_type = RawTrimKind::Singular;
            disjoint_set::union(
                &mut endpoint_parent,
                legacy_trim_endpoint(trim_index, 0, offset)?,
                legacy_trim_endpoint(trim_index, 1, offset)?,
            );
        }
    }
    for trim_indexes in &edge_trim_indexes {
        let Some(first) = trim_indexes.first() else {
            continue;
        };
        for trim_index in trim_indexes.iter().skip(1) {
            for edge_endpoint in 0..2 {
                disjoint_set::union(
                    &mut endpoint_parent,
                    legacy_trim_endpoint_for_edge(&trims[*first], *first, edge_endpoint, offset)?,
                    legacy_trim_endpoint_for_edge(
                        &trims[*trim_index],
                        *trim_index,
                        edge_endpoint,
                        offset,
                    )?,
                );
            }
        }
    }
    let mut root_vertices =
        ctx.alloc_filled(endpoint_count, None, "Rhino legacy Brep root vertices")?;
    let mut vertices = Vec::new();
    let mut endpoint_vertices = Vec::new();
    for endpoint in 0..endpoint_count {
        let root = disjoint_set::root(&mut endpoint_parent, endpoint);
        let index = match root_vertices[root] {
            Some(index) => index,
            None => {
                let position_in_array = vertices.len();
                let index = i32::try_from(position_in_array)
                    .map_err(|_| error(offset, "legacy Brep vertex index overflow"))?;

                root_vertices[root] = Some(position_in_array);
                vertices.push(LegacyVertex {
                    vertex: RawBrepVertex {
                        index,
                        point: CoordinateLane::Derived([0.0; 3]),
                        edges: Vec::new(),
                        tolerance: 0.0,
                        source_range: 0..0,
                    },
                    point_sum: [0.0; 3],
                    point_scale: [0.0; 3],
                    point_count: 0,
                });
                position_in_array
            }
        };
        endpoint_vertices.push(index);
    }
    let mut edges = Vec::new();
    let mut loose_vertices = std::collections::HashMap::new();
    // Grouped vertices take every trimmed endpoint before the point map is
    // seeded, so a trimless edge at that point joins the grouped vertex.
    for (edge_index, curve) in edge_curves.iter().enumerate() {
        let Some(trim_index) = edge_trim_indexes[edge_index].first() else {
            continue;
        };
        let endpoints = grouped_edge_vertices(trims, &endpoint_vertices, *trim_index, offset)?;
        for (vertex, point) in endpoints
            .into_iter()
            .zip([curve.endpoints[0], curve.endpoints[1]])
        {
            vertices[vertex].add_point(point);
        }
    }
    for (index, vertex) in vertices.iter().enumerate() {
        if vertex.point_count == 0 {
            continue;
        }
        let Some(point) = vertex.mean_point() else {
            continue;
        };
        if point.iter().any(|coordinate| coordinate.is_nan()) {
            continue;
        }
        loose_vertices.entry(vertex_key(point)).or_insert(index);
    }
    for (edge_index, curve) in edge_curves.iter().enumerate() {
        let endpoints = if let Some(trim_index) = edge_trim_indexes[edge_index].first() {
            grouped_edge_vertices(trims, &endpoint_vertices, *trim_index, offset)?
        } else {
            let start = legacy_vertex(
                &mut vertices,
                &mut loose_vertices,
                curve.endpoints[0],
                curve.offset,
            )?;
            let end = legacy_vertex(
                &mut vertices,
                &mut loose_vertices,
                curve.endpoints[1],
                curve.offset,
            )?;
            for (vertex, point) in [start, end]
                .into_iter()
                .zip([curve.endpoints[0], curve.endpoints[1]])
            {
                vertices[vertex].add_point(point);
            }
            warnings.push_coded(
                crate::loss::RhinoLossCode::RedundantFieldRepaired,
                format_args!(
                    "legacy major-2 Brep edge {edge_index} has no trim; synthesized vertices from its C3 endpoints"
                ),
            );
            [start, end]
        };
        let edge_index_i32 = i32::try_from(edge_index)
            .map_err(|_| error(curve.offset, "legacy Brep edge index overflow"))?;
        let trim_indexes = &edge_trim_indexes[edge_index];
        let tolerance = trim_indexes
            .iter()
            .map(|trim| trims[*trim].legacy_tolerances[1])
            .filter(|value| value.is_finite() && *value >= 0.0)
            .fold(0.0, f64::max);
        let mut stored_trim_indexes = Vec::new();
        for trim in trim_indexes {
            stored_trim_indexes.push(
                i32::try_from(*trim)
                    .map_err(|_| error(curve.offset, "legacy Brep trim index overflow"))?,
            );
        }
        let endpoints = [
            i32::try_from(endpoints[0])
                .map_err(|_| error(curve.offset, "legacy Brep vertex index overflow"))?,
            i32::try_from(endpoints[1])
                .map_err(|_| error(curve.offset, "legacy Brep vertex index overflow"))?,
        ];
        edges.push(RawBrepEdge {
            index: edge_index_i32,
            curve: edge_index_i32,
            proxy_reversed: false,
            proxy_domain: curve.domain,
            vertices: endpoints,
            trims: stored_trim_indexes,
            tolerance,
            domain: curve.domain,
            source_range: 0..0,
        });
    }
    let mut normalized_vertices = Vec::new();
    for vertex in vertices {
        normalized_vertices.push(vertex.into_vertex().ok_or_else(|| {
            error(
                offset,
                "legacy Brep vertex mean left the scaled endpoint range",
            )
        })?);
    }
    let mut vertices = normalized_vertices;
    for (trim_index, trim) in trims.iter_mut().enumerate() {
        trim.vertices = [
            i32::try_from(endpoint_vertices[legacy_trim_endpoint(trim_index, 0, offset)?])
                .map_err(|_| error(offset, "legacy Brep vertex index overflow"))?,
            i32::try_from(endpoint_vertices[legacy_trim_endpoint(trim_index, 1, offset)?])
                .map_err(|_| error(offset, "legacy Brep vertex index overflow"))?,
        ];
    }
    for edge in &edges {
        for vertex in edge.vertices {
            let vertex = slot(vertex, vertices.len(), "legacy Brep edge vertex")?;

            vertices[vertex].edges.push(edge.index);
        }
    }
    for edge in &edges {
        let mut loops = std::collections::HashMap::new();
        if edge.trims.len() > 1 {
            for &t in &edge.trims {
                let i = slot(t, trims.len(), "legacy Brep edge trim")?;
                cadmpeg_core::decode::insert_unique(&mut loops, trims[i].loop_index, ());
            }
        }
        for trim_index in &edge.trims {
            let trim_index = slot(*trim_index, trims.len(), "legacy Brep edge trim")?;
            let loop_index = trims[trim_index].loop_index;
            trims[trim_index].trim_type = if edge.trims.len() == 1 {
                RawTrimKind::Boundary
            } else if loops.get(&loop_index) == Some(&None) {
                RawTrimKind::Seam
            } else {
                RawTrimKind::Mated
            };
        }
    }
    for (vertex_index, vertex) in vertices.iter_mut().enumerate() {
        let mut tolerance: f64 = 0.0;
        for edge_index in &vertex.edges {
            let edge_index = slot(*edge_index, edges.len(), "legacy Brep vertex edge")?;
            let edge = &edges[edge_index];
            tolerance = tolerance.max(edge.tolerance);
            let endpoint = if position(Some(edge.vertices[0])) == Some(vertex_index) {
                0
            } else if position(Some(edge.vertices[1])) == Some(vertex_index) {
                1
            } else {
                continue;
            };
            let curve = slot(edge.curve, edge_count, "legacy Brep edge curve")?;
            let expected = edge_curves[curve].endpoints[endpoint];
            let delta = [
                vertex.point[0] - expected[0],
                vertex.point[1] - expected[1],
                vertex.point[2] - expected[2],
            ];
            tolerance = tolerance.max(delta[0].portable_hypot(delta[1]).portable_hypot(delta[2]));
        }
        vertex.tolerance = tolerance;
    }
    (*raw_vertices, *raw_edges) = (vertices, edges);
    Ok(())
}

fn legacy_curve_shape(
    decoded: &crate::curves::DecodedGeometry,
    offset: usize,
) -> Result<(Interval, [[f64; 3]; 2]), GeometryError> {
    let crate::curves::DecodedGeometry::Curve { curve } = decoded else {
        return Err(error(offset, "legacy Brep polycurve is not a curve"));
    };
    let domain = match curve {
        crate::decoded_curve::DecodedCurve::Compound {
            children,
            end_parameter,
            ..
        } => {
            let first = children
                .first()
                .ok_or_else(|| error(offset, "legacy Brep polycurve has no parameter range"))?;
            Interval(FiniteVector::from([first.0, *end_parameter]))
        }
        crate::decoded_curve::DecodedCurve::Leaf { .. } => {
            return Err(error(
                offset,
                "legacy Brep polycurve has no parameter range",
            ));
        }
    };
    let endpoints = legacy_decoded_curve_endpoints(curve, offset)?;
    Ok((domain, endpoints))
}

fn legacy_decoded_curve_endpoints(
    curve: &crate::decoded_curve::DecodedCurve,
    offset: usize,
) -> Result<[[f64; 3]; 2], GeometryError> {
    let geometry = match curve {
        crate::decoded_curve::DecodedCurve::Compound { children, .. } => {
            let first = children
                .first()
                .ok_or_else(|| error(offset, "legacy Brep polycurve has no first segment"))?;
            let last = children
                .last()
                .ok_or_else(|| error(offset, "legacy Brep polycurve has no last segment"))?;
            return Ok([
                legacy_decoded_curve_endpoints(&first.1, offset)?[0],
                legacy_decoded_curve_endpoints(&last.1, offset)?[1],
            ]);
        }
        crate::decoded_curve::DecodedCurve::Leaf { geometry, .. } => geometry,
    };
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let control_points = nurbs.control_points();
            let first = control_points
                .first()
                .ok_or_else(|| error(offset, "legacy Brep curve has no first pole"))?;
            let last = control_points
                .last()
                .ok_or_else(|| error(offset, "legacy Brep curve has no last pole"))?;
            Ok([[first.x, first.y, first.z], [last.x, last.y, last.z]])
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let endpoint = [
                center.x + ref_direction.x * radius,
                center.y + ref_direction.y * radius,
                center.z + ref_direction.z * radius,
            ];
            Ok([endpoint, endpoint])
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate_curve)) => {
            let point = degenerate_curve.point().get();
            let point = [point.x, point.y, point.z];
            Ok([point, point])
        }
        _ => Err(error(offset, "legacy Brep curve has no finite endpoints")),
    }
}

fn legacy_trim_endpoint(
    trim_index: usize,
    endpoint: usize,
    offset: usize,
) -> Result<usize, GeometryError> {
    trim_index
        .checked_mul(2)
        .and_then(|base| base.checked_add(endpoint))
        .ok_or_else(|| error(offset, "legacy Brep trim endpoint overflow"))
}

fn legacy_trim_endpoint_for_edge(
    trim: &RawBrepTrim,
    trim_index: usize,
    edge_endpoint: usize,
    offset: usize,
) -> Result<usize, GeometryError> {
    let trim_endpoint = if trim.reversed_3d {
        1_usize
            .checked_sub(edge_endpoint)
            .ok_or_else(|| error(offset, "legacy Brep trim endpoint overflow"))?
    } else {
        edge_endpoint
    };
    legacy_trim_endpoint(trim_index, trim_endpoint, offset)
}

fn grouped_edge_vertices(
    trims: &[RawBrepTrim],
    endpoint_vertices: &[usize],
    trim_index: usize,
    offset: usize,
) -> Result<[usize; 2], GeometryError> {
    let trim = &trims[trim_index];
    Ok([
        endpoint_vertices[legacy_trim_endpoint_for_edge(trim, trim_index, 0, offset)?],
        endpoint_vertices[legacy_trim_endpoint_for_edge(trim, trim_index, 1, offset)?],
    ])
}

fn vertex_key(point: [f64; 3]) -> [u64; 3] {
    point.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

fn legacy_vertex(
    vertices: &mut Vec<LegacyVertex>,
    by_point: &mut std::collections::HashMap<[u64; 3], usize>,
    point: [f64; 3],
    position: usize,
) -> Result<usize, GeometryError> {
    if !point.iter().any(|x| x.is_nan()) {
        let key = vertex_key(point);
        if let Some(&index) = by_point.get(&key) {
            return Ok(index);
        }
        by_point.insert(key, vertices.len());
    }
    let index = vertices.len();
    let stored_index =
        i32::try_from(index).map_err(|_| error(position, "legacy Brep vertex index overflow"))?;

    vertices.push(LegacyVertex {
        vertex: RawBrepVertex {
            index: stored_index,
            point: CoordinateLane::Derived(point),
            edges: Vec::new(),
            tolerance: 0.0,
            source_range: 0..0,
        },
        point_sum: [0.0; 3],
        point_scale: [0.0; 3],
        point_count: 0,
    });
    Ok(index)
}

fn read_mesh_slot_loop<'a>(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    face_count: usize,
    (label, mut read_present): (
        &'static str,
        impl FnMut(&mut BoundedReader<'a>) -> Result<bool, crate::chunks::FramingError>,
    ),
    children: &mut Vec<Range<usize>>,
    warnings: &mut Diagnostics,
) -> Result<(Vec<Option<RawBrepMesh>>, bool), GeometryError> {
    let bytes = reader.backing_bytes();
    let mut slots = ctx.alloc_filled(face_count, None, label)?;
    let mut degraded = false;
    for slot in &mut slots {
        let step = (|| -> Result<Option<RawBrepMesh>, GeometryError> {
            if !read_present(reader)? {
                return Ok(None);
            }
            let start = reader.position();
            let object = chunk_at(bytes, start, reader.end(), archive, false)?;
            children.push(object.range());
            reader.advance_past(&object)?;
            read_mesh_slot(bytes, &object, archive, label, warnings)
        })();
        match warnings.optional(
            step,
            crate::loss::RhinoLossCode::BrepMeshCacheDegraded,
            format_args!("{label} degraded"),
        )? {
            Some(mesh) => *slot = mesh,
            None => {
                degraded = true;
                break;
            }
        }
    }
    Ok((slots, degraded))
}

fn read_legacy_mesh_sides(
    ctx: &DecodeContext<'_>,
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    face_count: usize,
    warnings: &mut Diagnostics,
) -> Result<(Vec<Option<RawBrepMesh>>, Range<usize>), GeometryError> {
    let start = reader.position();
    let (slots, degraded) = read_mesh_slot_loop(
        ctx,
        reader,
        archive,
        face_count,
        ("legacy Brep mesh cache slot", |r| Ok(r.u8()? != 0)),
        &mut Vec::new(),
        warnings,
    )?;
    if degraded {
        reader.skip_remaining()?;
    }
    Ok((slots, start..reader.position()))
}

pub(crate) fn supported_class(uuid: Uuid) -> bool {
    matches!(
        uuid,
        ON_BREP | LEGACY_TRIMMED_SURFACE | LEGACY_BREP | TL_BREP
    )
}

fn read_children(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<Option<RawBrepCarrier>>, GeometryError> {
    let chunk = anonymous_chunk(reader, archive)?;
    let mut child_reader = body_reader(bytes, &chunk)?;
    let version_offset = child_reader.position();
    let version = child_reader.u8()?;
    if version >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            "unsupported Brep polymorphic-array version",
        ));
    }
    let count = count(&mut child_reader, MAX_BREP_ITEMS)?;
    let mut direct_ranges = Vec::new();
    direct_ranges.push(version_offset..child_reader.position());
    let mut slots = Vec::new();
    for _ in 0..count {
        let presence_start = child_reader.position();
        let present = child_reader.i32()?;
        direct_ranges.push(presence_start..child_reader.position());
        match present {
            0 => slots.push(None),
            1 => {
                let child_start = child_reader.position();
                let child_chunk = chunk_at(bytes, child_start, child_reader.end(), archive, false)?;
                let child_end = child_chunk.next_offset();
                let class = parse_class_wrapper(bytes, child_chunk.range(), archive, warnings)?;
                let consumed = child_end
                    .checked_sub(child_start)
                    .ok_or_else(|| error(child_start, "Brep child range underflow"))?;
                child_reader.skip(consumed)?;
                slots.push(Some(RawBrepCarrier::Object(RawBrepChild {
                    class_uuid: class.class_uuid,
                    class_data_range: class.class_data_range,
                    source_range: child_start..child_end,
                })));
            }
            _ => return Err(error(presence_start, "invalid Brep slot presence")),
        }
    }
    finish_anonymous_chunk(
        reader,
        &chunk,
        &child_reader,
        direct_ranges.iter(),
        "Brep",
        warnings,
    )?;
    Ok(slots)
}

fn read_raw_array<T>(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    label: &str,
    minimum_record_bytes: usize,
    warnings: &mut Diagnostics,
    mut parse: impl FnMut(&mut BoundedReader<'_>, usize) -> Result<T, GeometryError>,
) -> Result<(Vec<T>, Range<usize>), GeometryError> {
    read_anonymous(bytes, reader, archive, warnings, |child| {
        let count = raw_array_start(child, label, minimum_record_bytes)?;
        let mut result = Vec::new();
        for _ in 0..count {
            let start = child.position();
            result.push(parse(child, start)?);
        }
        Ok(result)
    })
}

fn read_vertices(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(Vec<RawBrepVertex>, Range<usize>), GeometryError> {
    read_raw_array(
        bytes,
        reader,
        archive,
        "vertex",
        40,
        warnings,
        |child, start| {
            let index = child.i32()?;
            let point = point(child)?;
            let edges = indexes(child)?;
            let tolerance = child.f64()?;
            Ok(RawBrepVertex {
                index,
                point: CoordinateLane::Admitted(point.0),
                edges,
                tolerance,
                source_range: start..child.position(),
            })
        },
    )
}

fn unstamped_legacy_layout(
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    count: usize,
    field: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if archive.value() >= 3 && writer_version.is_none() && count > 0 {
        losses.push(crate::loss::RhinoLossCode::SourceWriterStampUnverified.note(format_args!("Brep {field} read with the pre-2002 layout for {count} records because the archive has no writer-version stamp")));
    }
}

fn read_edges(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(Vec<RawBrepEdge>, Range<usize>), GeometryError> {
    read_anonymous(bytes, reader, archive, warnings, |child| {
        let count = raw_array_start(child, "edge", 44)?;
        let current = archive.value() >= 3 && writer_version.is_some_and(|v| v >= 200_206_180);
        unstamped_legacy_layout(archive, writer_version, count, "edge domains", losses);
        let mut result = Vec::new();
        for _ in 0..count {
            let start = child.position();
            let index = child.i32()?;
            let curve = child.i32()?;
            let proxy_offset = child.position();
            let proxy_reversed = match child.i32()? {
                0 => false,
                1 => true,
                _ => return Err(error(proxy_offset, "invalid edge proxy reversal")),
            };
            let proxy_domain = interval(child)?;
            let vertices = [child.i32()?, child.i32()?];
            let trims = indexes(child)?;
            let tolerance = child.f64()?;
            let domain = if current {
                interval(child)?
            } else {
                proxy_domain
            };
            result.push(RawBrepEdge {
                index,
                curve,
                proxy_reversed,
                proxy_domain,
                vertices,
                trims,
                tolerance,
                domain,
                source_range: start..child.position(),
            });
        }
        Ok(result)
    })
}

fn read_trims(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    warnings: &mut Diagnostics,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(Vec<RawBrepTrim>, Range<usize>), GeometryError> {
    read_anonymous(bytes, reader, archive, warnings, |child| {
        let count = raw_array_start(child, "trim", 132)?;
        let current = archive.value() >= 3 && writer_version.is_some_and(|v| v >= 200_206_180);
        unstamped_legacy_layout(
            archive,
            writer_version,
            count,
            "trim domains and proxy senses",
            losses,
        );
        let mut result = Vec::new();
        for _ in 0..count {
            let start = child.position();
            let index = child.i32()?;
            let curve = child.i32().map(|value| (value != -1).then_some(value))?;
            let proxy_domain = interval(child)?;
            let edge = child.i32().map(|value| (value != -1).then_some(value))?;
            let vertices = [child.i32()?, child.i32()?];
            let reversed_offset = child.position();
            let reversed_3d = match child.i32()? {
                0 => false,
                1 => true,
                _ => return Err(error(reversed_offset, "invalid trim reversal")),
            };
            let trim_type_offset = child.position();
            let trim_type = RawTrimKind::parse(child.i32()?)
                .ok_or_else(|| error(trim_type_offset, "invalid trim enum value"))?;
            let iso_offset = child.position();
            let iso = RawTrimIso::parse(child.i32()?)
                .ok_or_else(|| error(iso_offset, "invalid trim enum value"))?;
            let loop_index = child.i32()?;
            let tolerances = [child.f64()?, child.f64()?];
            let (domain, proxy_reversed, reserved) = if current {
                let domain = interval(child)?;
                let proxy_reversed_offset = child.position();
                let proxy_reversed = match child.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(error(proxy_reversed_offset, "invalid trim reversal")),
                };
                let reserved = child.take(31)?.to_vec();
                (domain, proxy_reversed, reserved)
            } else {
                child.skip(48)?;
                (proxy_domain, false, Vec::new())
            };
            let legacy_tolerances = [child.f64()?, child.f64()?];
            result.push(RawBrepTrim {
                index,
                curve,
                proxy_domain,
                edge,
                vertices,
                reversed_3d,
                trim_type,
                iso,
                loop_index,
                tolerances,
                domain,
                proxy_reversed,
                reserved,
                legacy_tolerances,
                source_range: start..child.position(),
            });
        }
        Ok(result)
    })
}

fn read_loops(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(Vec<RawBrepLoop>, Range<usize>), GeometryError> {
    read_raw_array(
        bytes,
        reader,
        archive,
        "loop",
        20,
        warnings,
        |child, start| {
            let index = child.i32()?;
            let trims = indexes(child)?;
            let loop_type_offset = child.position();
            let loop_type = RawLoopKind::parse(child.i32()?)
                .ok_or_else(|| error(loop_type_offset, "invalid loop enum value"))?;
            let face = child.i32()?;
            Ok(RawBrepLoop {
                index,
                trims,
                loop_type,
                face,
                source_range: start..child.position(),
            })
        },
    )
}

fn read_faces(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<(Vec<RawBrepFace>, Range<usize>), GeometryError> {
    read_anonymous(bytes, reader, archive, warnings, |child| {
        let version_offset = child.position();
        let version = child.u8()?;
        if version >> 4 != 1 || version & 0x0f > 2 {
            return Err(GeometryError::unsupported(
                version_offset,
                "unsupported Brep face-array version",
            ));
        }
        let count = count(child, MAX_BREP_ITEMS)?;
        if count
            .checked_mul(20)
            .is_none_or(|bytes| bytes > child.remaining())
        {
            return Err(error(
                child.position(),
                "face count exhausts payload before allocation",
            ));
        }
        let mut result = Vec::new();
        for _ in 0..count {
            let record_start = child.position();
            let index = child.i32()?;
            let loops = indexes(child)?;
            let surface = child.i32()?;
            let reversed_offset = child.position();
            let reversed_surface = match child.i32()? {
                0 => false,
                1 => true,
                _ => return Err(error(reversed_offset, "invalid face surface reversal")),
            };
            let material_channel = child.i32()?;
            result.push(RawBrepFace {
                index,
                loops,
                surface,
                reversed_surface,
                material_channel,
                uuid: None,
                color: None,
                source_range: record_start..child.position(),
            });
        }
        if version & 0x0f >= 1 {
            for face in &mut result {
                face.uuid = Some(uuid(child)?);
            }
        }
        if version & 0x0f >= 2 {
            let present_offset = child.position();
            let present = child.u8()?;
            if present > 1 {
                return Err(error(present_offset, "invalid face-color presence"));
            }
            if present != 0 {
                for face in &mut result {
                    let color = child.array::<4>()?;
                    if color != [255, 255, 255, 255] {
                        face.color = Some(color);
                    }
                }
            }
        }
        Ok(result)
    })
}

/// The mesh of one filled cache slot, or nothing where the slot holds a null
/// object. A slot that holds anything else is empty with a loss.
pub(crate) fn read_mesh_slot(
    bytes: &[u8],
    object: &Chunk,
    archive: ArchiveVersion,
    label: &str,
    warnings: &mut Diagnostics,
) -> Result<Option<RawBrepMesh>, GeometryError> {
    const DEGRADED: crate::loss::RhinoLossCode = crate::loss::RhinoLossCode::BrepMeshCacheDegraded;
    let parsed = parse_class_wrapper_with_userdata(bytes, object.range(), archive, warnings);
    let Some((class, userdata)) =
        warnings.optional(parsed, DEGRADED, format_args!("{label} degraded"))?
    else {
        return Ok(None);
    };
    if class.class_uuid == Uuid::nil() {
        return Ok(None);
    }
    if !supported_mesh(class.class_uuid) {
        warnings.push_coded(DEGRADED, format_args!("{label} has wrong class"));
        return Ok(None);
    }
    Ok(Some(RawBrepMesh {
        mesh: RawBrepChild {
            class_uuid: class.class_uuid,
            class_data_range: class.class_data_range,
            source_range: object.header_start..object.next_offset(),
        },
        userdata,
    }))
}

fn read_mesh_sides(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    face_count: usize,
    warnings: &mut Diagnostics,
) -> Result<(Vec<Option<RawBrepMesh>>, Range<usize>), GeometryError> {
    let chunk = anonymous_chunk(reader, archive)?;
    let mut child = body_reader(bytes, &chunk)?;
    let mut children = Vec::new();
    let (slots, degraded) = read_mesh_slot_loop(
        ctx,
        &mut child,
        archive,
        face_count,
        ("Brep mesh cache slot", BoundedReader::bool),
        &mut children,
        warnings,
    )?;
    if degraded {
        reader.advance_past(&chunk)?;
    } else {
        finish_anonymous_direct_chunk(reader, &chunk, &child, &children, "Brep", warnings)?;
    }
    Ok((slots, chunk.range()))
}

fn read_regions(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    face_count: usize,
    warnings: &mut Diagnostics,
) -> Result<RegionRead, GeometryError> {
    let chunk = anonymous_chunk(reader, archive)?;
    let mut outer = body_reader(bytes, &chunk)?;
    let parsed = (|| {
        let wrapper_version_offset = outer.position();
        if outer.i32()? != 1 || outer.i32()? < 0 {
            return Err(GeometryError::unsupported(
                wrapper_version_offset,
                "unsupported Brep region wrapper",
            ));
        }
        if !outer.bool()? {
            outer.skip_remaining()?;
            return Ok((Vec::new(), Vec::new(), None, false));
        }
        let (nested_chunk, mut topology, (topology_major, topology_minor)) =
            crate::chunks::open_versioned_anonymous(
                bytes,
                outer.position(),
                outer.end(),
                archive,
                "invalid Brep region topology chunk",
            )?;
        if topology_major != 1 || topology_minor < 0 {
            return Err(GeometryError::unsupported(
                nested_chunk.body().start,
                "unsupported Brep region-topology version",
            ));
        }
        let sides_start = topology.position();
        let sides = read_region_sides(bytes, &mut topology, archive, warnings)?;
        let sides_range = sides_start..topology.position();
        let regions_start = topology.position();
        let regions = read_region_records(bytes, &mut topology, archive, warnings)?;
        let regions_range = regions_start..topology.position();
        finish_anonymous_direct_chunk(
            &mut outer,
            &nested_chunk,
            &topology,
            &[sides_range, regions_range],
            "Brep",
            warnings,
        )?;
        if face_count.checked_mul(2) != Some(sides.len()) {
            return Err(error(
                outer.position(),
                "redundant Brep region face-side count mismatch",
            ));
        }
        outer.skip_remaining()?;
        Ok((sides, regions, Some(nested_chunk.range()), true))
    })();
    reader.advance_past(&chunk)?;
    let Some((sides, regions, nested, inline_region_loaded)) = warnings.optional(
        parsed,
        crate::loss::RhinoLossCode::RedundantFieldRepaired,
        "invalid optional Brep region topology discarded",
    )?
    else {
        return Ok((Vec::new(), Vec::new(), Some(chunk.range()), false));
    };
    crate::chunks::warn_checksum(
        bytes,
        &chunk,
        nested.as_slice(),
        "Brep region wrapper",
        warnings,
    )?;
    Ok((sides, regions, Some(chunk.range()), inline_region_loaded))
}

fn read_region_topology_userdata(
    bytes: &[u8],
    extra: &ClassUserdata,
    archive: ArchiveVersion,
    face_count: usize,
    warnings: &mut Diagnostics,
) -> Result<RegionRead, GeometryError> {
    let mut parent = BoundedReader::new(bytes, extra.payload_range.start, extra.payload_range.end)?;
    let (topology_chunk, mut topology, (major, minor)) = crate::chunks::open_versioned_anonymous(
        bytes,
        parent.position(),
        parent.end(),
        archive,
        "invalid Brep userdata region topology chunk",
    )?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::unsupported(
            topology_chunk.body().start,
            "unsupported Brep userdata region-topology version",
        ));
    }
    let sides_start = topology.position();
    let sides = read_region_sides(bytes, &mut topology, archive, warnings)?;
    let sides_range = sides_start..topology.position();
    let regions_start = topology.position();
    let regions = read_region_records(bytes, &mut topology, archive, warnings)?;
    let regions_range = regions_start..topology.position();
    finish_anonymous_direct_chunk(
        &mut parent,
        &topology_chunk,
        &topology,
        &[sides_range, regions_range],
        "Brep",
        warnings,
    )?;
    let skipped = parent.skip_remaining()?;
    if skipped != 0 {
        warnings.push(format_args!(
            "Brep region-topology userdata skipped {skipped} trailing bytes"
        ));
    }
    if face_count.checked_mul(2) != Some(sides.len()) {
        return Err(error(
            extra.range.start,
            "redundant Brep region face-side count mismatch",
        ));
    }
    Ok((sides, regions, Some(extra.range.clone()), true))
}

fn read_region_sides<'a>(
    bytes: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<RawBrepFaceSide>, GeometryError> {
    let (chunk, mut child, count) = region_array(bytes, reader, archive)?;
    let mut result = Vec::new();
    let mut children = Vec::new();
    for _ in 0..count {
        let (body, source) =
            region_element(bytes, &mut child, archive, ON_BREP_FACE_SIDE, warnings)?;
        children.push(source.clone());
        let mut child = BoundedReader::new(bytes, body.start, body.end)?;
        result.push(RawBrepFaceSide {
            index: child.i32()?,
            region: child.i32()?,
            face: child.i32()?,
            direction: child.i32()?,
            source_range: source,
        });
        child.skip_remaining()?;
    }
    finish_anonymous_direct_chunk(reader, &chunk, &child, &children, "Brep", warnings)?;
    Ok(result)
}

fn read_region_records<'a>(
    bytes: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
) -> Result<Vec<RawBrepRegion>, GeometryError> {
    let (chunk, mut child, count) = region_array(bytes, reader, archive)?;
    let mut result = Vec::new();
    let mut children = Vec::new();
    let mut index_mismatch = false;
    for position in 0..count {
        let (body, source) = region_element(bytes, &mut child, archive, ON_BREP_REGION, warnings)?;
        children.push(source.clone());
        let mut child = BoundedReader::new(bytes, body.start, body.end)?;
        let index = child.i32()?;
        index_mismatch |= usize::try_from(index).ok() != Some(position);
        let region_type = child.i32()?;
        let sides = indexes(&mut child)?;
        let bounds = bbox(&mut child)?;
        child.skip_remaining()?;
        result.push(RawBrepRegion {
            region_type,
            sides,
            bounds,
            source_range: source,
        });
    }
    finish_anonymous_direct_chunk(reader, &chunk, &child, &children, "Brep", warnings)?;
    if index_mismatch {
        warnings.push_coded(
            crate::loss::RhinoLossCode::RedundantFieldRepaired,
            format_args!(
                "redundant Brep region positional index mismatch; serialized array order used"
            ),
        );
    }
    Ok(result)
}

fn region_array<'a>(
    bytes: &'a [u8],
    reader: &mut BoundedReader<'a>,
    archive: ArchiveVersion,
) -> Result<(Chunk, BoundedReader<'a>, usize), GeometryError> {
    let (chunk, mut child, (major, minor)) = crate::chunks::open_versioned_anonymous(
        bytes,
        reader.position(),
        reader.end(),
        archive,
        "expected bounded anonymous Brep chunk",
    )?;
    if major != 1 || minor < 0 {
        return Err(GeometryError::unsupported(
            chunk.body().start,
            "unsupported region array version",
        ));
    }
    let count = count(&mut child, MAX_BREP_ITEMS)?;
    Ok((chunk, child, count))
}

fn region_element(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    expected_class: Uuid,
    warnings: &mut Diagnostics,
) -> Result<(Range<usize>, Range<usize>), GeometryError> {
    let start = reader.position();
    if archive.value() < 60 {
        let (chunk, child, (major, minor)) =
            crate::chunks::open_versioned_chunk(bytes, start, reader.end(), archive)?;
        reader.advance_past(&chunk)?;
        if major != 1 || minor < 0 {
            return Err(GeometryError::unsupported(
                start,
                "unsupported raw region element version",
            ));
        }
        Ok((
            child.position()..chunk.body().end,
            start..chunk.next_offset(),
        ))
    } else {
        let chunk = crate::chunks::chunk_at(bytes, start, reader.end(), archive, false)?;
        let class = parse_class_wrapper(bytes, chunk.range(), archive, warnings)?;
        if class.class_uuid != expected_class {
            return Err(error(start, "unexpected Brep region element class"));
        }
        reader.advance_past(&chunk)?;
        let class_data = BoundedReader::new(
            bytes,
            class.class_data_range.start,
            class.class_data_range.end,
        )?;
        let (payload, body, (major, minor)) = crate::chunks::open_versioned_anonymous(
            bytes,
            class_data.position(),
            class_data.end(),
            archive,
            "invalid Brep region element chunk",
        )?;
        if major != 1 || minor < 0 {
            return Err(GeometryError::unsupported(
                payload.body().start,
                "unsupported Brep region element version",
            ));
        }
        Ok((
            body.position()..payload.body().end,
            start..chunk.next_offset(),
        ))
    }
}

fn validate_rings(raw: &RawBrep, resolved: &ResolvedBrep) -> Result<(), GeometryError> {
    for (loop_index, loop_record) in raw.loops.iter().enumerate() {
        let ring = &resolved.loops[loop_index].trims;
        let Some(first_trim) = ring.first() else {
            return Err(error(loop_record.source_range.start, "loop ring is empty"));
        };
        if matches!(
            loop_record.loop_type,
            RawLoopKind::CurveOnSurface | RawLoopKind::PointOnSurface
        ) {
            let trim = &raw.trims[*first_trim];
            let expected_trim_type = if loop_record.loop_type == RawLoopKind::CurveOnSurface {
                RawTrimKind::CurveOnSurface
            } else {
                RawTrimKind::PointOnSurface
            };
            if ring.len() != 1 || trim.trim_type != expected_trim_type {
                return Err(error(
                    loop_record.source_range.start,
                    "procedural Brep loop must contain its matching single trim",
                ));
            }
            continue;
        }
        for pair in ring.windows(2) {
            let left = &resolved.trims[pair[0]];
            let right = &resolved.trims[pair[1]];
            let left_end = left.vertices[1];
            let right_start = right.vertices[0];
            if left_end != right_start {
                return Err(GeometryError::malformed(
                    loop_record.source_range.start,
                    format!(
                        "loop ring is discontinuous between trims {} and {} ({} != {})",
                        pair[0], pair[1], left_end, right_start
                    ),
                ));
            }
        }
        let first = &resolved.trims[*first_trim];
        let last_trim = ring
            .last()
            .copied()
            .ok_or_else(|| error(loop_record.source_range.start, "loop ring is empty"))?;
        let last = &resolved.trims[last_trim];
        let first_start = first.vertices[0];
        let last_end = last.vertices[1];
        if first_start != last_end {
            return Err(error(
                loop_record.source_range.start,
                "loop ring is not closed",
            ));
        }
    }
    Ok(())
}

fn validate_regions(raw: &RawBrep) -> Result<Vec<ResolvedFaceSide>, GeometryError> {
    let offset = raw
        .regions
        .first()
        .map_or(0, |region| region.source_range.start);
    if raw.faces.len().checked_mul(2) != Some(raw.face_sides.len()) {
        return Err(error(offset, "region side count is invalid"));
    }
    let mut infinite = 0_usize;
    let mut sides = Vec::new();
    for (index, side) in raw.face_sides.iter().enumerate() {
        let Some(face) = position(Some(side.face)).filter(|face| *face < raw.faces.len()) else {
            return Err(error(
                side.source_range.start,
                "region face-side index is invalid",
            ));
        };
        let expected = if index.is_multiple_of(2) { 1 } else { -1 };
        if side.direction != expected {
            return Err(error(
                side.source_range.start,
                "region side direction is invalid",
            ));
        }
        if index.checked_div(2) != Some(face) {
            return Err(error(
                side.source_range.start,
                "region side face position is invalid",
            ));
        }
        let region = match side.region {
            -1 => None,
            value => {
                let Some(region) =
                    position(Some(value)).filter(|region| *region < raw.regions.len())
                else {
                    return Err(error(
                        side.source_range.start,
                        "region membership is invalid",
                    ));
                };
                Some(region)
            }
        };
        sides.push(ResolvedFaceSide { face, region });
    }
    let mut listed_sides = HashSet::new();
    for (index, region) in raw.regions.iter().enumerate() {
        if !matches!(region.region_type, 0 | 1) {
            return Err(error(region.source_range.start, "region record is invalid"));
        }
        if region.region_type == 0 {
            infinite = infinite
                .checked_add(1)
                .ok_or_else(|| error(region.source_range.start, "region count overflow"))?;
        }
        for side in &region.sides {
            let side = slot(*side, raw.face_sides.len(), "region side")?;
            if !listed_sides.insert(side) || sides[side].region != Some(index) {
                return Err(error(
                    region.source_range.start,
                    "region membership is not reciprocal",
                ));
            }
        }
    }
    if sides
        .iter()
        .enumerate()
        .any(|(index, side)| side.region.is_some() && !listed_sides.contains(&index))
    {
        return Err(error(offset, "region membership is not reciprocal"));
    }
    if infinite != 1 {
        return Err(error(offset, "region topology needs one infinite region"));
    }
    Ok(sides)
}

fn raw_array_start(
    reader: &mut BoundedReader<'_>,
    label: &str,
    minimum_record_bytes: usize,
) -> Result<usize, GeometryError> {
    let version_offset = reader.position();
    let version = reader.u8()?;
    if version >> 4 != 1 {
        return Err(GeometryError::unsupported(
            version_offset,
            format!("unsupported {label} array version"),
        ));
    }
    Ok(reader.checked_count(minimum_record_bytes, MAX_BREP_ITEMS)?)
}

fn indexes(reader: &mut BoundedReader<'_>) -> Result<Vec<i32>, GeometryError> {
    let count = count(reader, MAX_BREP_ITEMS)?;
    let mut result = Vec::new();
    for _ in 0..count {
        result.push(reader.i32()?);
    }
    Ok(result)
}

fn count(reader: &mut BoundedReader<'_>, cap: usize) -> Result<usize, GeometryError> {
    Ok(reader.checked_count(4, cap)?)
}

fn position(value: Option<i32>) -> Option<usize> {
    value.and_then(|value| usize::try_from(value).ok())
}

fn slot(value: i32, len: usize, label: &str) -> Result<usize, GeometryError> {
    position(Some(value))
        .filter(|slot| *slot < len)
        .ok_or_else(|| GeometryError::unpositioned(format!("{label} reference is out of range")))
}

fn slots(values: &[i32], len: usize, label: &str) -> Result<Vec<usize>, GeometryError> {
    let mut result = Vec::new();
    for value in values {
        result.push(slot(*value, len, label)?);
    }
    Ok(result)
}

fn slot_pair(values: [i32; 2], len: usize, label: &str) -> Result<[usize; 2], GeometryError> {
    Ok([slot(values[0], len, label)?, slot(values[1], len, label)?])
}

fn child_slot(
    carriers: &[Option<RawBrepCarrier>],
    index: i32,
    expected: RawBrepBaseType,
) -> Option<usize> {
    let slot = position(Some(index))?;
    carriers
        .get(slot)
        .and_then(Option::as_ref)
        .filter(|child| child.base_type() == expected)
        .map(|_| slot)
}

fn positions_drifted<T>(values: &[T], index: impl Fn(&T) -> i32) -> bool {
    values
        .iter()
        .enumerate()
        .any(|(position_in_array, value)| position(Some(index(value))) != Some(position_in_array))
}

fn validate_edge_incidences(raw: &RawBrep, resolved: &ResolvedBrep) -> Result<(), GeometryError> {
    let mut incidences = std::collections::HashMap::new();
    for (i, v) in resolved.vertices.iter().enumerate() {
        for &e in &v.edges {
            let entry = incidences.entry((i, e)).or_insert(0_usize);
            *entry = entry.checked_add(1).ok_or_else(|| {
                error(
                    raw.vertices[i].source_range.start,
                    "edge incidence count overflow",
                )
            })?;
        }
    }
    for (edge_index, edge) in resolved.edges.iter().enumerate() {
        for trim_index in &edge.trims {
            let trim = &resolved.trims[*trim_index];
            if trim.edge.is_some()
                && !((trim.vertices[0] == edge.vertices[0] && trim.vertices[1] == edge.vertices[1])
                    || (trim.vertices[0] == edge.vertices[1]
                        && trim.vertices[1] == edge.vertices[0]))
            {
                return Err(error(
                    raw.edges[edge_index].source_range.start,
                    "edge/trim endpoint incidence mismatch",
                ));
            }
        }
        for (endpoint, vertex) in edge.vertices.iter().enumerate() {
            let expected = if edge.vertices[0] == edge.vertices[1] {
                2
            } else {
                1
            };
            let count = incidences
                .get(&(*vertex, edge_index))
                .copied()
                .unwrap_or_default();
            if count != expected {
                return Err(GeometryError::malformed(
                    raw.edges[edge_index].source_range.start,
                    if edge.vertices[0] == edge.vertices[1] && endpoint == 1 {
                        format!("closed edge incidence is duplicated incorrectly for edge {edge_index} ({},{}): expected {expected}, got {count}", edge.vertices[0], edge.vertices[1])
                    } else {
                        format!("edge/vertex incidence mismatch for edge {edge_index} ({},{}), vertex {vertex}: expected {expected}, got {count}", edge.vertices[0], edge.vertices[1])
                    },
                ));
            }
        }
    }
    Ok(())
}

fn unique(values: &[i32], label: &str) -> Result<(), GeometryError> {
    let mut seen = HashSet::new();
    for value in values {
        if seen.contains(value) {
            return Err(GeometryError::unpositioned(format!(
                "{label} reference is duplicated"
            )));
        }

        seen.insert(*value);
    }
    Ok(())
}

fn ordered_interval(value: Interval, label: &str) -> Result<(), GeometryError> {
    let [low, high] = value.0.get();
    let unset = (low == ON_UNSET_VALUE && high == ON_UNSET_VALUE)
        || (low == ON_UNSET_POSITIVE_VALUE && high == ON_UNSET_POSITIVE_VALUE);
    let empty = (low == ON_UNSET_VALUE && high == ON_UNSET_POSITIVE_VALUE)
        || (low == ON_UNSET_POSITIVE_VALUE && high == ON_UNSET_VALUE);
    if !(unset || empty || low < high) {
        return Err(GeometryError::unpositioned(format!("{label} is invalid")));
    }
    Ok(())
}

fn finite_tolerance(value: f64, label: &str) -> Result<BrepTolerance, GeometryError> {
    BrepTolerance::new(value)
        .ok_or_else(|| GeometryError::unpositioned(format!("{label} is invalid")))
}

fn finite_tolerances(values: [f64; 2], label: &str) -> Result<[BrepTolerance; 2], GeometryError> {
    Ok([
        finite_tolerance(values[0], label)?,
        finite_tolerance(values[1], label)?,
    ])
}

fn point(reader: &mut BoundedReader<'_>) -> Result<Point3, GeometryError> {
    let offset = reader.position();
    let values =
        crate::wire::read_finite_array::<3, cadmpeg_ir::scalar::FiniteReal>(reader, "Brep point")?
            .map(cadmpeg_ir::scalar::FiniteReal::get);
    FiniteVector::new(values)
        .map(Point3)
        .ok_or_else(|| error(offset, "Brep point is not finite"))
}

fn supported_mesh(uuid: Uuid) -> bool {
    uuid == crate::mesh::ON_MESH
}

fn anonymous_chunk(
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
) -> Result<Chunk, GeometryError> {
    Ok(crate::chunks::anonymous_chunk(
        reader,
        archive,
        "expected bounded anonymous Brep chunk",
    )?)
}

fn body_reader<'a>(bytes: &'a [u8], chunk: &Chunk) -> Result<BoundedReader<'a>, GeometryError> {
    Ok(BoundedReader::new(
        bytes,
        chunk.body().start,
        chunk.body().end,
    )?)
}

fn read_anonymous<T>(
    bytes: &[u8],
    reader: &mut BoundedReader<'_>,
    archive: ArchiveVersion,
    warnings: &mut Diagnostics,
    read: impl FnOnce(&mut BoundedReader<'_>) -> Result<T, GeometryError>,
) -> Result<(T, Range<usize>), GeometryError> {
    let chunk = anonymous_chunk(reader, archive)?;
    let mut child = body_reader(bytes, &chunk)?;
    let value = read(&mut child)?;
    let range = chunk.range();
    finish_anonymous_direct_chunk(reader, &chunk, &child, &[], "Brep", warnings)?;
    Ok((value, range))
}

#[cfg(test)]
mod tests {
    #[test]
    fn numerical_followup_legacy_vertex_mean_refuses_a_broken_scaled_sum() {
        assert_eq!(super::scaled_mean(3.0, 3), Some(1.0));
        assert_eq!(super::scaled_mean(-3.0, 3), Some(-1.0));
        assert_eq!(super::scaled_mean(1.5, 3), Some(0.5));
        assert_eq!(super::scaled_mean(3.0 + 5.0 * f64::EPSILON, 3), Some(1.0));
        assert_eq!(super::scaled_mean(3.3, 3), None);
    }

    #[test]
    fn numerical_followup_legacy_vertex_mean_stays_finite() {
        for endpoints in [[1e308, 1e308], [-1e308, 1e308]] {
            let mut vertices = Vec::new();
            super::legacy_vertex(
                &mut vertices,
                &mut std::collections::HashMap::new(),
                [endpoints[0], 0., 0.],
                0,
            )
            .unwrap();
            for x in endpoints {
                vertices[0].add_point([x, 0., 0.]);
            }
            let vertex = vertices.pop().unwrap().into_vertex().unwrap();
            assert_eq!(
                vertex.point.get(),
                [(endpoints[0] / 2.0 + endpoints[1] / 2.0), 0., 0.]
            );
        }
    }

    use super::{
        body_kind_rests_on_missing_stamp, finite_tolerance, legacy_curve_shape, ordered_interval,
        read_children, read_mesh_sides, read_region_records, read_region_topology_userdata,
        read_vertices, serialized_body_kind, validate_rings, BrepBodyKind, RawBrep,
        RawBrepBaseType, RawBrepCarrier, RawBrepChild, RawBrepEdge, RawBrepFace, RawBrepFaceSide,
        RawBrepLoop, RawBrepMesh, RawBrepRegion, RawBrepTrim, RawBrepVertex, RawLoopKind,
        RawSolidFlag, RawTrimIso, RawTrimKind, ResolvedBrep, ResolvedFace, ResolvedLoop,
        ResolvedTrim, ResolvedVertex, SolidState, ValidatedRawBrep, ON_BREP_FACE_SIDE,
        ON_BREP_REGION, ON_UNSET_POSITIVE_VALUE, ON_UNSET_VALUE, OPENNURBS4,
        V5_BREP_REGION_TOPOLOGY_USERDATA,
    };

    fn parse(
        bytes: &[u8],
        range: std::ops::Range<usize>,
        archive: ArchiveVersion,
        writer_version: Option<i64>,
        userdata: &[crate::class_wrapper::UserdataDescriptor],
    ) -> Result<super::BrepParse, GeometryError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
            .expect("build the decode context");
        super::parse(&ctx, bytes, range, archive, writer_version, userdata)
    }

    use crate::chunks::{ArchiveVersion, BoundedReader};
    use crate::class_wrapper::ClassUserdata;
    use crate::geometry_error::GeometryError;
    use crate::loss::Diagnostics;
    use crate::settings::{BoundingBox, Interval};
    use crate::test_support::class_userdata;
    use crate::test_support::test_archive::packed_array;
    use crate::test_support::test_dump::{crc_chunk, crc_chunk_excluding};
    use crate::wire::Uuid;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::scalar::FiniteVector;
    use std::ops::Range;

    fn finite_interval(endpoints: [f64; 2]) -> Interval {
        Interval(FiniteVector::new(endpoints).expect("finite interval"))
    }

    fn anonymous(body: &[u8]) -> Vec<u8> {
        crc_chunk(ArchiveVersion::V5, crate::wire::ANONYMOUS, body)
    }

    /// An anonymous chunk of `direct` and then `nested`, whose own checksum the
    /// chunk leaves out.
    fn anonymous_mixed(direct: &[u8], nested: &[&[u8]]) -> Vec<u8> {
        let body = [direct, &nested.concat()].concat();
        let children = direct.len()..body.len();
        crc_chunk_excluding(
            ArchiveVersion::V5,
            crate::wire::ANONYMOUS,
            &body,
            std::slice::from_ref(&children),
        )
    }

    fn region_face_side(index: i32, region: i32, face: i32, direction: i32) -> Vec<u8> {
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(0_i32.to_le_bytes());
        body.extend(index.to_le_bytes());
        body.extend(region.to_le_bytes());
        body.extend(face.to_le_bytes());
        body.extend(direction.to_le_bytes());
        anonymous(&body)
    }

    fn region_record(index: i32, region_type: i32, sides: &[i32], bounds: [f64; 6]) -> Vec<u8> {
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(0_i32.to_le_bytes());
        body.extend(index.to_le_bytes());
        body.extend(region_type.to_le_bytes());
        body.extend(
            i32::try_from(sides.len())
                .expect("side count")
                .to_le_bytes(),
        );
        body.extend(sides.iter().flat_map(|value| value.to_le_bytes()));
        body.extend(bounds.into_iter().flat_map(f64::to_le_bytes));
        anonymous(&body)
    }

    fn region_array(entries: &[u8], count: i32) -> Vec<u8> {
        let mut header = 1_i32.to_le_bytes().to_vec();
        header.extend(0_i32.to_le_bytes());
        header.extend(count.to_le_bytes());
        anonymous_mixed(&header, &[entries])
    }

    fn region_topology_v6_payload() -> Vec<u8> {
        let sides = [
            class_wrapper_for(ON_BREP_FACE_SIDE, &region_face_side(0, 0, 0, 1)),
            class_wrapper_for(ON_BREP_FACE_SIDE, &region_face_side(1, 0, 0, -1)),
        ]
        .concat();
        let side_array = region_array(&sides, 2);
        let region = class_wrapper_for(
            ON_BREP_REGION,
            &region_record(0, 0, &[0, 1], [-1.0, -1.0, 0.0, 2.0, 2.0, 1.0]),
        );
        let region_array = region_array(&region, 1);
        let mut header = 1_i32.to_le_bytes().to_vec();
        header.extend(0_i32.to_le_bytes());
        anonymous_mixed(&header, &[&side_array, &region_array])
    }

    fn region_topology_userdata_descriptor(range: Range<usize>) -> ClassUserdata {
        class_userdata(
            range,
            V5_BREP_REGION_TOPOLOGY_USERDATA,
            V5_BREP_REGION_TOPOLOGY_USERDATA,
            Some(OPENNURBS4),
        )
    }

    #[test]
    fn v6_region_topology_arrays_unwrap_polymorphic_records() {
        let payload = region_topology_v6_payload();
        let descriptor = region_topology_userdata_descriptor(0..payload.len());
        let mut warnings = Diagnostics::new();
        let (sides, regions, _, loaded) = read_region_topology_userdata(
            &payload,
            &descriptor,
            ArchiveVersion::V6,
            1,
            &mut warnings,
        )
        .expect("V6 region topology userdata");

        assert!(loaded);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        assert_eq!(
            sides.iter().map(|side| side.direction).collect::<Vec<_>>(),
            [1, -1]
        );
        assert_eq!(regions[0].sides, vec![0, 1]);
    }

    #[test]
    fn region_element_class_wrapper_checksum_reaches_the_caller() {
        let mut face_side = class_wrapper_for(ON_BREP_FACE_SIDE, &region_face_side(0, 0, 0, 1));
        let class =
            crate::chunks::chunk_at(&face_side, 0, face_side.len(), ArchiveVersion::V5, false)
                .expect("class wrapper");
        let uuid = crate::chunks::chunk_at(
            &face_side,
            class.body().start,
            class.body().end,
            ArchiveVersion::V5,
            true,
        )
        .expect("class uuid");
        face_side[uuid.body().end] ^= 1;
        let sides = [
            face_side,
            class_wrapper_for(ON_BREP_FACE_SIDE, &region_face_side(1, 0, 0, -1)),
        ]
        .concat();
        let side_array = region_array(&sides, 2);
        let region = class_wrapper_for(
            ON_BREP_REGION,
            &region_record(0, 0, &[0, 1], [-1.0, -1.0, 0.0, 2.0, 2.0, 1.0]),
        );
        let region_array = region_array(&region, 1);
        let mut header = 1_i32.to_le_bytes().to_vec();
        header.extend(0_i32.to_le_bytes());
        let payload = anonymous_mixed(&header, &[&side_array, &region_array]);
        let descriptor = region_topology_userdata_descriptor(0..payload.len());
        let mut warnings = Diagnostics::new();
        let (read_sides, regions, _, loaded) = read_region_topology_userdata(
            &payload,
            &descriptor,
            ArchiveVersion::V6,
            1,
            &mut warnings,
        )
        .expect("bad class-wrapper CRC still reads the region");

        assert!(loaded);
        assert_eq!(read_sides.len(), 2);
        assert_eq!(regions.len(), 1);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.code == Some(crate::loss::RhinoLossCode::IntegrityFailure)),
            "class-wrapper checksum was dropped: {warnings:?}"
        );
    }

    fn class_wrapper(data: &[u8]) -> Vec<u8> {
        class_wrapper_for(Uuid::from_canonical([9; 16]), data)
    }

    fn class_wrapper_for(class_uuid: Uuid, data: &[u8]) -> Vec<u8> {
        crate::test_support::test_dump::class_wrapper(
            ArchiveVersion::V5,
            class_uuid.to_wire(),
            data,
        )
    }

    fn mesh_class_wrapper_with_userdata() -> Vec<u8> {
        use crate::test_support::test_dump;
        let class = crate::mesh::ON_MESH.to_wire();
        let userdata = test_dump::class_userdata_v2_with_class_and_item_direct_payload(
            ArchiveVersion::V5,
            class,
            crate::mesh::V5_MESH_DOUBLE_VERTICES.to_wire(),
            Uuid::nil().to_wire(),
            50,
            202_400,
            &[0],
        );
        test_dump::class_wrapper_with_userdata(ArchiveVersion::V5, class, &[], &userdata)
    }

    fn raw_child(base_type: RawBrepBaseType) -> RawBrepCarrier {
        RawBrepCarrier::Object(RawBrepChild {
            class_uuid: match base_type {
                RawBrepBaseType::Curve => crate::curves::POLYCURVE,
                RawBrepBaseType::Surface => crate::surfaces::NURBS_SURFACE,
                RawBrepBaseType::Other => Uuid::nil(),
            },
            class_data_range: 0..0,
            source_range: 0..0,
        })
    }

    fn one_face_raw() -> RawBrep {
        let interval = finite_interval([0.0, 1.0]);
        let vertices = [[0, 2], [0, 1], [1, 2]]
            .into_iter()
            .enumerate()
            .map(|(index, edges)| RawBrepVertex {
                index: i32::try_from(index).expect("index"),
                point: super::CoordinateLane::Admitted(
                    crate::test_support::point3([
                        f64::from(u8::from(index == 1)),
                        f64::from(u8::from(index == 2)),
                        0.0,
                    ])
                    .0,
                ),
                edges: edges.into_iter().collect(),
                tolerance: 0.0,
                source_range: 0..0,
            })
            .collect();
        let endpoints = [[0, 1], [1, 2], [2, 0]];
        let edges = endpoints
            .into_iter()
            .enumerate()
            .map(|(index, vertices)| RawBrepEdge {
                index: i32::try_from(index).expect("index"),
                curve: 0,
                proxy_reversed: false,
                proxy_domain: interval,
                vertices,
                trims: vec![i32::try_from(index).expect("index")],
                tolerance: 0.0,
                domain: interval,
                source_range: 0..0,
            })
            .collect();
        let trims = endpoints
            .into_iter()
            .enumerate()
            .map(|(index, vertices)| RawBrepTrim {
                index: i32::try_from(index).expect("index"),
                curve: Some(0),
                proxy_domain: interval,
                edge: Some(i32::try_from(index).expect("index")),
                vertices,
                reversed_3d: false,
                trim_type: RawTrimKind::Boundary,
                iso: RawTrimIso::None,
                loop_index: 0,
                tolerances: [0.0, 0.0],
                domain: interval,
                proxy_reversed: false,
                reserved: Vec::new(),
                legacy_tolerances: [0.0, 0.0],
                source_range: 0..0,
            })
            .collect();
        RawBrep {
            c2: vec![Some(raw_child(RawBrepBaseType::Curve))],
            c3: vec![Some(raw_child(RawBrepBaseType::Curve))],
            surfaces: vec![Some(raw_child(RawBrepBaseType::Surface))],
            vertices,
            edges,
            trims,
            loops: vec![RawBrepLoop {
                index: 0,
                trims: vec![0, 1, 2],
                loop_type: RawLoopKind::Outer,
                face: 0,
                source_range: 0..0,
            }],
            faces: vec![RawBrepFace {
                index: 0,
                loops: vec![0],
                surface: 0,
                reversed_surface: false,
                material_channel: 0,
                uuid: None,
                color: None,
                source_range: 0..0,
            }],
            ..RawBrep::default()
        }
    }

    #[test]
    fn each_solid_cache_value_is_named_and_kept() {
        for (value, state) in [
            (0, SolidState::Unset),
            (1, SolidState::OutwardNormals),
            (2, SolidState::InwardNormals),
            (3, SolidState::NotSolid),
        ] {
            assert_eq!(RawSolidFlag::parse(value), RawSolidFlag::Known(state));
            assert_eq!(RawSolidFlag::parse(value).stored(), Some(value));
        }
        for value in [-1, 4, i32::MAX] {
            assert_eq!(RawSolidFlag::parse(value), RawSolidFlag::OutOfRange(value));
            assert_eq!(RawSolidFlag::parse(value).stored(), Some(value));
        }
    }

    #[test]
    fn body_kind_gauge_charges_only_when_a_missing_stamp_changes_the_kind() {
        assert_eq!(
            serialized_body_kind(RawSolidFlag::Known(SolidState::OutwardNormals), None, false),
            BrepBodyKind::Solid
        );
        assert!(body_kind_rests_on_missing_stamp(
            RawSolidFlag::Known(SolidState::OutwardNormals),
            None,
            false
        ));
        assert!(body_kind_rests_on_missing_stamp(
            RawSolidFlag::Known(SolidState::InwardNormals),
            None,
            false
        ));

        assert!(!body_kind_rests_on_missing_stamp(
            RawSolidFlag::Known(SolidState::OutwardNormals),
            Some(200_210_020),
            false
        ));
        assert!(!body_kind_rests_on_missing_stamp(
            RawSolidFlag::Known(SolidState::OutwardNormals),
            None,
            true
        ));
        assert!(!body_kind_rests_on_missing_stamp(
            RawSolidFlag::Known(SolidState::Unset),
            None,
            false
        ));
        assert!(!body_kind_rests_on_missing_stamp(
            RawSolidFlag::Unstamped,
            None,
            false
        ));

        let mut raw = one_face_raw();
        raw.is_solid = RawSolidFlag::Known(SolidState::OutwardNormals);
        let validated = ValidatedRawBrep::try_new(raw).expect("valid Brep");
        let (kind, substituted) = validated.body_kind(None);
        assert_eq!(kind, BrepBodyKind::Solid);
        assert_eq!(
            substituted.as_ref().map(|loss| &loss.code),
            Some(&crate::loss::RhinoLossCode::TopologyBodyKindGaugeSubstituted.kind())
        );
        assert_eq!(validated.body_kind(Some(200_210_020)).1, None);
    }

    #[test]
    fn solid_flag_cutoff_discriminates_pre_and_post_200210020() {
        for state in [SolidState::OutwardNormals, SolidState::InwardNormals] {
            assert_eq!(
                serialized_body_kind(RawSolidFlag::Known(state), Some(200_210_019), false),
                BrepBodyKind::Sheet
            );
            assert_eq!(
                serialized_body_kind(RawSolidFlag::Known(state), Some(200_210_020), false),
                BrepBodyKind::Solid
            );
            assert_eq!(
                serialized_body_kind(RawSolidFlag::Known(state), Some(200_210_019), true),
                BrepBodyKind::Solid
            );
        }
    }

    #[test]
    fn trimless_legacy_edge_synthesizes_vertices_with_warning() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let domain = finite_interval([0.0, 1.0]);
        let mut raw = RawBrep::default();
        let mut curves = vec![
            super::LegacyEdgeCurve {
                offset: 0,
                domain,
                endpoints: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            },
            super::LegacyEdgeCurve {
                offset: 1,
                domain,
                endpoints: [[0.0, 0.0, 0.0], [1.0 + f64::EPSILON, 0.0, 0.0]],
            },
        ];
        let mut warnings = crate::loss::Diagnostics::new();
        super::legacy_topology(&ctx, 0, &mut curves, &mut raw, &mut warnings)
            .expect("legacy topology");
        // Exact shared origin merges; 1.0 and 1.0 + EPSILON stay distinct.
        assert_eq!(raw.vertices.len(), 3);
        assert_eq!(raw.edges.len(), 2);
        assert_eq!(raw.edges[0].vertices[0], raw.edges[1].vertices[0]);
        assert_ne!(raw.edges[0].vertices[1], raw.edges[1].vertices[1]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings.iter().all(|warning| {
                warning.code == Some(crate::loss::RhinoLossCode::RedundantFieldRepaired)
            }),
            "{warnings:?}"
        );
    }

    #[test]
    fn untrimmed_legacy_edge_joins_the_grouped_vertex_at_its_point() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let domain = finite_interval([0.0, 1.0]);
        let mut raw = RawBrep::default();
        raw.trims.push(RawBrepTrim {
            index: 0,
            curve: Some(0),
            proxy_domain: domain,
            edge: Some(0),
            vertices: [0, 0],
            reversed_3d: false,
            trim_type: RawTrimKind::Boundary,
            iso: RawTrimIso::None,
            loop_index: 0,
            tolerances: [0.0, 0.0],
            domain,
            proxy_reversed: false,
            reserved: Vec::new(),
            legacy_tolerances: [0.0, 0.0],
            source_range: 0..0,
        });
        raw.loops.push(RawBrepLoop {
            index: 0,
            trims: vec![0],
            loop_type: RawLoopKind::Outer,
            face: 0,
            source_range: 0..0,
        });
        let mut curves = vec![
            super::LegacyEdgeCurve {
                offset: 0,
                domain,
                endpoints: [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            },
            super::LegacyEdgeCurve {
                offset: 1,
                domain,
                endpoints: [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
            },
            super::LegacyEdgeCurve {
                offset: 2,
                domain,
                endpoints: [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            },
        ];
        let mut warnings = crate::loss::Diagnostics::new();
        super::legacy_topology(&ctx, 0, &mut curves, &mut raw, &mut warnings)
            .expect("legacy topology");
        let shared = raw.edges[0].vertices[0];
        assert_eq!(raw.edges[0].vertices, [shared, shared]);
        assert_eq!(
            raw.vertices[usize::try_from(shared).expect("vertex index")].point,
            super::CoordinateLane::Derived([1.0, 0.0, 0.0])
        );
        assert_eq!(raw.edges[1].vertices[0], shared);
        assert_ne!(raw.edges[1].vertices[1], shared);
        assert_ne!(raw.edges[2].vertices[0], shared);
        assert_eq!(raw.vertices.len(), 4);
    }

    fn degenerate_trim_raw(trim_type: RawTrimKind, curve: Option<i32>) -> RawBrep {
        let interval = finite_interval([0.0, 1.0]);
        RawBrep {
            c2: vec![Some(raw_child(RawBrepBaseType::Curve))],
            c3: Vec::new(),
            surfaces: vec![Some(raw_child(RawBrepBaseType::Surface))],
            vertices: vec![RawBrepVertex {
                index: 0,
                point: super::CoordinateLane::Admitted(crate::test_support::point3([0.0; 3]).0),
                edges: Vec::new(),
                tolerance: 0.0,
                source_range: 0..0,
            }],
            edges: Vec::new(),
            trims: vec![RawBrepTrim {
                index: 0,
                curve,
                proxy_domain: interval,
                edge: None,
                vertices: [0, 0],
                reversed_3d: false,
                trim_type,
                iso: RawTrimIso::None,
                loop_index: 0,
                tolerances: [0.0, 0.0],
                domain: interval,
                proxy_reversed: false,
                reserved: Vec::new(),
                legacy_tolerances: [0.0, 0.0],
                source_range: 0..0,
            }],
            loops: vec![RawBrepLoop {
                index: 0,
                trims: vec![0],
                loop_type: RawLoopKind::Outer,
                face: 0,
                source_range: 0..0,
            }],
            faces: vec![RawBrepFace {
                index: 0,
                loops: vec![0],
                surface: 0,
                reversed_surface: false,
                material_channel: 0,
                uuid: None,
                color: None,
                source_range: 0..0,
            }],
            ..RawBrep::default()
        }
    }

    #[test]
    fn a_legacy_polycurve_domain_spans_its_admitted_parameters() {
        let point = |x: f64| {
            crate::decoded_curve::DecodedCurve::leaf(
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                    cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(
                        cadmpeg_ir::math::Point3::new(x, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                Diagnostics::new(),
            )
        };
        let finite = |value: f64| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap();
        let polycurve = crate::decoded_curve::DecodedCurve::Compound {
            children: vec![(finite(-1.5), point(1.0)), (finite(2.0), point(2.0))],
            end_parameter: finite(6.25),
            scale: crate::settings::MillimeterScale::IDENTITY,
            warnings: Diagnostics::new(),
        };
        let polycurve = crate::curves::DecodedGeometry::Curve { curve: polycurve };
        let (domain, endpoints) = legacy_curve_shape(&polycurve, 0).expect("polycurve shape");
        assert_eq!(domain, finite_interval([-1.5, 6.25]));
        assert_eq!(endpoints, [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]);
    }

    #[test]
    fn negative_array_count_is_rejected_before_allocation() {
        let mut bytes = vec![0x30, 0x10];
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        let error = parse(&bytes, 0..bytes.len(), ArchiveVersion::V5, None, &[])
            .expect_err("negative C2 count must fail");
        assert!(matches!(error, GeometryError::Malformed(_)));
    }

    #[test]
    fn raw_array_crc_mismatch_warns_and_consumes_wrapper() {
        let mut bytes = packed_array(&[]);
        let crc = bytes.len() - 1;
        bytes[crc] ^= 1;
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        read_vertices(&bytes, &mut reader, ArchiveVersion::V5, &mut warnings)
            .expect("recoverable vertex wrapper");
        assert_eq!(reader.remaining(), 0);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("Brep anonymous CRC mismatch"));
    }

    #[test]
    fn tolerance_accepts_explicit_signed_unset_values() {
        assert!(finite_tolerance(ON_UNSET_VALUE, "tolerance").is_ok());
        assert!(finite_tolerance(ON_UNSET_POSITIVE_VALUE, "tolerance").is_ok());
        assert!(matches!(
            finite_tolerance(-1.0, "tolerance"),
            Err(GeometryError::Malformed(crate::chunks::FramingError::Unpositioned { ref message }))
                if message.contains("tolerance")
        ));
    }

    #[test]
    fn interval_accepts_explicit_signed_unset_values() {
        for value in [
            finite_interval([ON_UNSET_VALUE, ON_UNSET_VALUE]),
            finite_interval([ON_UNSET_POSITIVE_VALUE, ON_UNSET_POSITIVE_VALUE]),
            finite_interval([ON_UNSET_VALUE, ON_UNSET_POSITIVE_VALUE]),
            finite_interval([ON_UNSET_POSITIVE_VALUE, ON_UNSET_VALUE]),
        ] {
            assert!(ordered_interval(value, "interval").is_ok());
        }
        assert!(matches!(
            ordered_interval(finite_interval([0.0, 0.0]), "interval"),
            Err(GeometryError::Malformed(crate::chunks::FramingError::Unpositioned { ref message }))
                if message.contains("interval")
        ));
    }

    fn degenerate_trim_resolved(curve: Option<usize>) -> ResolvedBrep {
        ResolvedBrep {
            vertices: vec![ResolvedVertex {
                edges: Vec::new(),
                tolerance: super::BrepTolerance::new(0.0).expect("valid source tolerance"),
            }],
            edges: Vec::new(),
            trims: vec![ResolvedTrim {
                curve,
                edge: None,
                vertices: [0, 0],
                loop_index: 0,
                parameter_tolerance: super::BrepTolerance::Unset,
                model_tolerance: super::BrepTolerance::Unset,
            }],
            loops: vec![ResolvedLoop {
                trims: vec![0],
                face: 0,
            }],
            faces: vec![ResolvedFace {
                surface: 0,
                loops: vec![0],
            }],
            face_sides: Vec::new(),
        }
    }

    #[test]
    fn procedural_loops_use_one_matching_trim_without_ring_closure() {
        let mut curve_loop = degenerate_trim_raw(RawTrimKind::CurveOnSurface, Some(0));
        curve_loop.loops[0].loop_type = RawLoopKind::CurveOnSurface;
        assert!(validate_rings(&curve_loop, &degenerate_trim_resolved(Some(0))).is_ok());

        let mut point_loop = degenerate_trim_raw(RawTrimKind::PointOnSurface, None);
        point_loop.loops[0].loop_type = RawLoopKind::PointOnSurface;
        assert!(validate_rings(&point_loop, &degenerate_trim_resolved(None)).is_ok());

        let mut mismatched = degenerate_trim_raw(RawTrimKind::PointOnSurface, None);
        mismatched.loops[0].loop_type = RawLoopKind::CurveOnSurface;
        assert!(matches!(
            validate_rings(&mismatched, &degenerate_trim_resolved(None)),
            Err(GeometryError::Malformed(crate::chunks::FramingError::Structural { ref message, .. }))
                if message.contains("matching single trim")
        ));
    }

    type MeshSides = Result<(Vec<Option<RawBrepMesh>>, Range<usize>), GeometryError>;

    type MeshSideReader = fn(
        &cadmpeg_core::decode::DecodeContext<'_>,
        &[u8],
        &mut BoundedReader<'_>,
        ArchiveVersion,
        usize,
        &mut Diagnostics,
    ) -> MeshSides;

    fn read_one_face_sides(
        read: MeshSideReader,
        bytes: &[u8],
        reader: &mut BoundedReader<'_>,
        warnings: &mut Diagnostics,
    ) -> MeshSides {
        cadmpeg_core::decode::test_support::with_decode_context(
            bytes,
            &cadmpeg_core::decode::DecodePolicy::service(),
            |ctx| read(ctx, bytes, reader, ArchiveVersion::V5, 1, warnings),
        )
    }

    #[test]
    fn mesh_side_wrapper_degrades_truncated_present_slot_without_losing_parent() {
        let bytes = anonymous(&[1]);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let (slots, _) = read_one_face_sides(read_mesh_sides, &bytes, &mut reader, &mut warnings)
            .expect("degraded cache");
        assert!(slots[0].is_none());
        assert!(!warnings.is_empty());
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn mesh_side_wrapper_keeps_good_first_slot_when_later_slot_fails() {
        let good = mesh_class_wrapper_with_userdata();
        let mut bad_length = vec![0x00, 0x00, 0x00, 0x40];
        bad_length.extend_from_slice(&999_u64.to_le_bytes());
        let mut body = vec![1_u8];
        let first = body.len()..body.len() + good.len();
        body.extend_from_slice(&good);
        body.push(1_u8);
        let second = body.len()..body.len() + bad_length.len();
        body.extend_from_slice(&bad_length);
        let bytes = crc_chunk_excluding(
            ArchiveVersion::V5,
            crate::wire::ANONYMOUS,
            &body,
            &[first, second],
        );
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let (slots, _) = cadmpeg_core::decode::test_support::with_decode_context(
            &bytes,
            &cadmpeg_core::decode::DecodePolicy::service(),
            |ctx| {
                read_mesh_sides(
                    ctx,
                    &bytes,
                    &mut reader,
                    ArchiveVersion::V5,
                    2,
                    &mut warnings,
                )
            },
        )
        .expect("degraded cache should keep good slot");
        assert_eq!(slots.len(), 2);
        assert!(
            slots[0].is_some(),
            "good first slot must be kept: {warnings:?}"
        );
        assert!(slots[1].is_none(), "failed second slot must be empty");
        assert!(
            warnings
                .iter()
                .any(|warning| warning.code
                    == Some(crate::loss::RhinoLossCode::BrepMeshCacheDegraded)),
            "expected BrepMeshCacheDegraded warning: {warnings:?}"
        );
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn region_wrapper_shorter_than_version_pair_is_discarded_with_warning() {
        let bytes = anonymous(&[1_u8, 2, 3, 4]);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let (sides, regions, nested, loaded) =
            super::read_regions(&bytes, &mut reader, ArchiveVersion::V5, 1, &mut warnings)
                .expect("short region wrapper must be discarded, not fail");
        assert!(sides.is_empty());
        assert!(regions.is_empty());
        assert!(nested.is_some());
        assert!(!loaded);
        assert!(
            !warnings.is_empty(),
            "expected warning for short region wrapper"
        );
    }

    #[test]
    fn mesh_side_wrapper_retains_nested_class_userdata() {
        let presence = [1_u8];
        let wrapper = mesh_class_wrapper_with_userdata();
        let bytes = anonymous_mixed(&presence, &[&wrapper]);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let (slots, _) = read_one_face_sides(read_mesh_sides, &bytes, &mut reader, &mut warnings)
            .expect("mesh cache with userdata");
        assert_eq!(slots.len(), 1);
        assert!(slots[0].is_some(), "warnings: {warnings:?}");
        assert_eq!(slots[0].as_ref().unwrap().userdata.len(), 1);
        assert_eq!(
            slots[0].as_ref().unwrap().userdata[0]
                .known()
                .unwrap()
                .item_uuid,
            crate::mesh::V5_MESH_DOUBLE_VERTICES
        );
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn polymorphic_array_preserves_null_and_classifies_wrong_base() {
        let mut body = vec![0x10];
        body.extend_from_slice(&2_i32.to_le_bytes());
        body.extend_from_slice(&0_i32.to_le_bytes());
        body.extend_from_slice(&1_i32.to_le_bytes());
        body.extend(class_wrapper(&[]));
        let bytes = anonymous(&body);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let array = read_children(
            &bytes,
            &mut reader,
            ArchiveVersion::V5,
            &mut Diagnostics::new(),
        )
        .expect("children");
        assert!(array[0].is_none());
        assert_eq!(
            array[1].as_ref().expect("wrong class").base_type(),
            RawBrepBaseType::Other
        );
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn region_record_index_mismatch_is_reported_at_parse() {
        let entries = [
            region_record(9, 0, &[1], [0.0; 6]),
            region_record(-1, 1, &[0], [0.0; 6]),
        ]
        .concat();
        let bytes = region_array(&entries, 2);
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let regions = read_region_records(&bytes, &mut reader, ArchiveVersion::V5, &mut warnings)
            .expect("regions with redundant indexes");
        assert_eq!(
            regions
                .iter()
                .map(|region| region.region_type)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(regions[0].sides, [1]);
        assert_eq!(regions[1].sides, [0]);
        assert_eq!(
            warnings.messages().collect::<Vec<_>>(),
            ["redundant Brep region positional index mismatch; serialized array order used"]
        );
    }

    #[test]
    fn positional_indexes_are_diagnostic_and_array_order_remains_authoritative() {
        let mut raw = one_face_raw();
        raw.vertices[0].index = 9;
        raw.edges[1].index = 9;
        raw.trims[2].index = 9;
        raw.loops[0].index = 9;
        raw.faces[0].index = 9;
        let validated = ValidatedRawBrep::try_new(raw).expect("positional indexes are redundant");
        assert_eq!(validated.warnings().len(), 5);
    }

    #[test]
    fn point_on_surface_trim_rejects_an_attributed_c2() {
        assert!(matches!(
            ValidatedRawBrep::try_new(degenerate_trim_raw(RawTrimKind::PointOnSurface, Some(0))),
            Err(GeometryError::Malformed(crate::chunks::FramingError::Structural { ref message, .. }))
                if message.contains("point-on-surface")
        ));
    }

    fn two_region_raw(first_side: i32, second_side: i32) -> RawBrep {
        let mut raw = one_face_raw();
        raw.face_sides = vec![
            RawBrepFaceSide {
                index: 0,
                region: 1,
                face: 0,
                direction: 1,
                source_range: 0..0,
            },
            RawBrepFaceSide {
                index: 1,
                region: 0,
                face: 0,
                direction: -1,
                source_range: 0..0,
            },
        ];
        let bounds = BoundingBox {
            minimum: crate::test_support::point3([0.0, 0.0, 0.0]),
            maximum: crate::test_support::point3([1.0, 1.0, 0.0]),
        };
        raw.regions = vec![
            RawBrepRegion {
                region_type: 0,
                sides: vec![first_side],
                bounds,
                source_range: 0..0,
            },
            RawBrepRegion {
                region_type: 1,
                sides: vec![second_side],
                bounds,
                source_range: 0..0,
            },
        ];
        raw
    }

    fn legacy_square_payload(
        corner: [f64; 3],
        loose: &[[[f64; 3]; 2]],
        faces_without_boundary: usize,
    ) -> Vec<u8> {
        use crate::test_support::test_archive::{polycurve_payload, segment_curve_payload};

        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let place = |[u, v]: [f64; 2]| [corner[0] + u, corner[1] + v, corner[2]];
        let sides = [0, 1, 2, 3].map(|side| [square[side], square[(side + 1) % 4]]);
        let segment = |dimension: i32, poles: &[f64]| {
            let class = crate::surfaces::NURBS_CURVE.to_wire();
            polycurve_payload(
                &[0.0, 1.0],
                &[(class, segment_curve_payload(dimension, poles))],
            )
        };
        let edges = sides
            .map(|side| side.map(place))
            .into_iter()
            .chain(loose.iter().copied())
            .collect::<Vec<_>>();

        let int = |value: usize| i32::try_from(value).expect("fixture count").to_le_bytes();
        let reals = |values: &[f64]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let mut payload = vec![0x20];
        for count in [1 + faces_without_boundary, edges.len(), 1, sides.len(), 0] {
            payload.extend(int(count));
        }
        payload.extend([0; 48]);
        for side in sides {
            payload.extend(segment(2, &side.concat()));
        }
        for edge in edges {
            payload.extend(segment(3, &edge.concat()));
        }
        for _ in 0..=faces_without_boundary {
            payload.push(0x10);
            for value in [3, 0, 2, 2, 2, 2, 0, 0] {
                payload.extend(int(value));
            }
            payload.extend([0; 48]);
            for _ in ["u", "v"] {
                payload.extend(int(2));
                payload.extend(reals(&[0.0, 1.0]));
            }
            payload.extend(int(4));
            for uv in [square[0], square[3], square[1], square[2]] {
                payload.extend(reals(&place(uv)));
            }
        }
        for face in 0..faces_without_boundary {
            payload.extend([int(face), int(0), int(0), int(0)].concat());
            payload.extend([0; 48]);
            payload.extend(int(0));
        }
        payload.extend([int(0), int(0), int(0), int(0)].concat());
        payload.extend([0; 48]);
        payload.extend(int(1));
        payload.extend([int(0), int(0)].concat());
        payload.extend([0; 32]);
        payload.extend(int(sides.len()));
        for side in 0..sides.len() {
            payload.extend(int(side));
            payload.extend((-1_i32).to_le_bytes());
            payload.push(1);
            payload.extend([int(side), int(0), int(0), int(0)].concat());
            payload.extend(reals(&[0.01, 0.01]));
        }
        payload.extend(vec![0; 1 + faces_without_boundary]);
        payload
    }

    fn legacy_vertices(payload: &[u8]) -> (Vec<[f64; 3]>, Vec<[i32; 2]>) {
        let parsed = parse(payload, 0..payload.len(), ArchiveVersion::V5, None, &[])
            .expect("parse the legacy Brep");
        let super::BrepParse::Valid(brep) = parsed else {
            panic!("a coherent legacy Brep");
        };
        let raw = brep.raw();
        (
            raw.vertices
                .iter()
                .map(|vertex| vertex.point.get())
                .collect(),
            raw.edges.iter().map(|edge| edge.vertices).collect(),
        )
    }

    #[test]
    fn a_legacy_edge_without_a_trim_leaves_the_face_corners_alone() {
        let corners = [
            [10.0, 0.0, 0.0],
            [11.0, 0.0, 0.0],
            [11.0, 1.0, 0.0],
            [10.0, 1.0, 0.0],
        ];
        let loose = [[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]];
        let payload = legacy_square_payload(corners[0], &[loose], 0);
        let (points, edges) = legacy_vertices(&payload);
        assert_eq!(points[..4], corners);
        assert_eq!(points[4..], loose);
        assert_eq!(edges, [[0, 1], [1, 2], [2, 3], [3, 0], [4, 5]]);
    }

    #[test]
    fn legacy_edges_without_a_trim_share_the_vertex_of_one_position() {
        let origin = [0.0, 0.0, 0.0];
        let loose = [[origin, [0.0, 0.0, 5.0]], [[0.0, 3.0, 0.0], origin]];
        let (points, edges) = legacy_vertices(&legacy_square_payload([10.0, 0.0, 0.0], &loose, 0));
        assert_eq!(points[4..], [origin, [0.0, 0.0, 5.0], [0.0, 3.0, 0.0]]);
        assert_eq!(edges[4..], [[4, 5], [6, 4]]);
    }

    #[test]
    fn a_legacy_face_without_a_boundary_is_given_up_alone() {
        let payload = legacy_square_payload([10.0, 0.0, 0.0], &[], 1);
        let parsed = parse(&payload, 0..payload.len(), ArchiveVersion::V5, None, &[])
            .expect("the bounded face remains");
        let super::BrepParse::Valid(brep) = parsed else {
            panic!("a coherent legacy Brep");
        };
        let raw = brep.raw();
        assert_eq!(raw.faces.len(), 1);
        assert_eq!(
            (raw.faces[0].surface, &raw.faces[0].loops[..]),
            (0, &[0][..])
        );
        assert_eq!((raw.surfaces.len(), raw.loops[0].face), (1, 0));
        assert_eq!((raw.edges.len(), raw.vertices.len()), (4, 4));
    }

    #[test]
    fn invalid_region_reciprocity_degrades_to_incidence_without_topology_failure() {
        let raw = two_region_raw(0, 1);
        let validated = ValidatedRawBrep::try_new(raw).expect("optional regions degrade");
        assert!(validated.raw().regions.is_empty());
        assert_eq!(validated.warnings().len(), 1);
    }
}
