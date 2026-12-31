// SPDX-License-Identifier: Apache-2.0
//! Typed AST for ISO 14739-1 compressed B-rep and single-wire bodies.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::model::geom::{BaseTopology, Surface};

/// Encoding form recorded for one compressed NURBS knot vector.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KnotForm {
    /// Distinct knots spaced evenly across `[0.0, 1.0]`.
    Uniform,
    /// Non-uniform knot vector stored as cumulative positive steps.
    Delta { unknown_form: bool },
    /// Two stored boundary-ratio parameters for a pseudo-uniform knot vector.
    PseudoUniform { raw: [f64; 2] },
}

/// Decompressed rational or non-rational tensor-product B-spline surface.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedNurbsSurface {
    pub(crate) degree_u: u32,
    pub(crate) degree_v: u32,
    pub(crate) mult_u: Vec<u32>,
    pub(crate) mult_v: Vec<u32>,
    pub(crate) count_u: usize,
    pub(crate) count_v: usize,
    pub(crate) closed_u: bool,
    pub(crate) closed_v: bool,
    /// Euclidean (unweighted) control points in U-major order (`u * count_v + v`).
    pub(crate) control_points: Vec<[f64; 3]>,
    /// Expanded knot vector in `u` (`count_u + degree_u + 1` values).
    pub(crate) knots_u: Vec<f64>,
    /// Expanded knot vector in `v` (`count_v + degree_v + 1` values).
    pub(crate) knots_v: Vec<f64>,
    pub(crate) knot_form_u: KnotForm,
    pub(crate) knot_form_v: KnotForm,
    /// Per-control-point weights in U-major order when rational.
    pub(crate) weights: Option<Vec<f64>>,
    /// True when the rational flag was set but `number_bit_weight == 0`.
    pub(crate) zero_weight_bits: bool,
    /// Patch points at the ends of the knot domain: `[u][v]`, low then high.
    pub(crate) corners: [[Option<[f64; 3]>; 2]; 2],
}

/// Parameterization variants of a compressed circle or arc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CompressedCircle {
    /// Full circle given by center and plane normal.
    ParticularFull { center: [f64; 3], normal: [f64; 3] },
    /// Half-circle (or three-point arc) given by a midpoint on the arc.
    ParticularHalf { middle: [f64; 3] },
    /// General circular arc given by center and whether the sweep exceeds pi.
    General {
        center: [f64; 3],
        over_half_turn: bool,
    },
}

/// Compressed cubic Hermite curve payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedHermite {
    /// Incremental offsets from each preceding point for the `n - 2` interior points.
    pub(crate) inner_deltas: Vec<[f64; 3]>,
    /// One tangent vector per point (`n` total).
    pub(crate) tangents: Vec<[f64; 3]>,
}

/// Compressed composite curve referencing previously stored or inline members.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedComposite {
    pub(crate) dimension: u32,
    pub(crate) is_closed: bool,
    /// Indices into the owning body's `curves` table.
    pub(crate) members: Vec<usize>,
}

/// Geometry payload of a compressed curve entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CompressedCurveKind {
    Line,
    Circle(CompressedCircle),
    Hermite(CompressedHermite),
    Composite(CompressedComposite),
    /// Curve deduced from an iso face's surface and sibling boundaries.
    Implicit {
        face_index: usize,
        side_index: u8,
    },
    /// Natural boundary curve of an iso NURBS patch.
    IsoBoundary {
        face_index: usize,
        side_index: u8,
    },
}

/// Endpoints stored on a compressed curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CompressedCurveEnds {
    /// Endpoints reference the body's `vertices` table.
    Vertices { start: usize, end: usize },
    /// Endpoints are inline 3D points (wire bodies and composite sub-curves).
    Points { start: [f64; 3], end: [f64; 3] },
    /// Endpoints are omitted and supplied by the owning iso NURBS face.
    Omitted,
}

/// One curve entry in a compressed body's curve table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedCurve {
    pub(crate) kind: CompressedCurveKind,
    pub(crate) ends: CompressedCurveEnds,
}

/// Surface payload carried by one compressed face.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CompressedFaceKind {
    IsoPlane {
        nx: f64,
        ny: f64,
        positive_z: bool,
    },
    IsoCylinder,
    IsoTorus {
        first_is_major: bool,
    },
    IsoSphere,
    IsoCone,
    IsoNurbs {
        sense: [bool; 3],
        surface: Box<CompressedNurbsSurface>,
        /// Corner vertex indices `[v3, v0, v1, v2]` between adjacent sides `(3,0),(0,1),(1,2),(2,3)`.
        loop_vertices: [Option<usize>; 4],
    },
    AnaPlane {
        nx: f64,
        ny: f64,
        positive_z: bool,
    },
    AnaCylinder {
        axis_point: [f64; 3],
        axis_direction: [f64; 3],
    },
    AnaTorus {
        center: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        point_on_torus: Option<[f64; 3]>,
    },
    AnaSphere {
        center: [f64; 3],
    },
    AnaCone {
        axis_point: [f64; 3],
        apex: [f64; 3],
    },
    AnaNurbs {
        surface: Box<CompressedNurbsSurface>,
    },
    AnaGeneric {
        surface: Box<Surface>,
    },
}

impl CompressedFaceKind {
    /// Returns true for isoparametrically bounded face kinds (`2..=7`).
    #[must_use]
    pub(crate) const fn is_iso(&self) -> bool {
        matches!(
            self,
            Self::IsoPlane { .. }
                | Self::IsoCylinder
                | Self::IsoTorus { .. }
                | Self::IsoSphere
                | Self::IsoCone
                | Self::IsoNurbs { .. }
        )
    }
}

/// One boundary loop of a compressed face.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedLoop {
    pub(crate) orientation_with_surface: bool,
    /// Indices into the owning body's `curves` table.
    pub(crate) curves: Vec<usize>,
}

/// One face record in a compressed B-rep body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedFace {
    pub(crate) kind: CompressedFaceKind,
    pub(crate) shell_index: usize,
    pub(crate) orientation_surface_with_shell: bool,
    pub(crate) is_trimmed: bool,
    pub(crate) loops: Vec<CompressedLoop>,
    /// Shared vertex between the deduced 3rd and 4th curves of an iso face.
    pub(crate) common_vertex: Option<usize>,
}

/// One compressed shell grouping iso-first faces and their original order flags.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedShell {
    pub(crate) single_face: bool,
    pub(crate) face_indices: Vec<usize>,
    pub(crate) is_iso_flags: Vec<bool>,
    /// Restored shell-order indices into `CompressedBrep::faces` when flags agree.
    pub(crate) shell_order: Option<Vec<usize>>,
}

/// One connected component (`connex`) of compressed shells.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedConnex {
    pub(crate) shells: Vec<CompressedShell>,
}

/// Non-fatal anomalies observed while decoding a compressed body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CompressedReadWarning {
    PseudoUniformKnots {
        face_index: usize,
        axis: char,
        raw: [f64; 2],
    },
    ZeroWeightBits {
        face_index: usize,
    },
    AnaTorusVertexLoopAmbiguous {
        face_index: usize,
    },
    ShellOrderFlagsMismatch {
        shell_index: usize,
    },
}

/// Complete decoded `PRC_TYPE_TOPO_BrepDataCompress` (`156`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedBrep {
    pub(crate) content_base: BaseTopology,
    pub(crate) bbox_behavior: u8,
    pub(crate) tolerance: f64,
    pub(crate) ref_bits: u32,
    pub(crate) iso_vertex_refs: u32,
    pub(crate) iso_edge_refs: u32,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) vertex_tolerances: Vec<Option<f64>>,
    pub(crate) curves: Vec<CompressedCurve>,
    pub(crate) faces: Vec<CompressedFace>,
    pub(crate) face_base_topos: Vec<BaseTopology>,
    pub(crate) connexes: Vec<CompressedConnex>,
    pub(crate) warnings: Vec<CompressedReadWarning>,
}

/// Complete decoded `PRC_TYPE_TOPO_SingleWireBodyCompress` (`155`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedWire {
    pub(crate) content_base: BaseTopology,
    pub(crate) bbox_behavior: u8,
    pub(crate) tolerance: f64,
    pub(crate) curves: Vec<CompressedCurve>,
    pub(crate) root_curve: usize,
}
