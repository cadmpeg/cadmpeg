// SPDX-License-Identifier: Apache-2.0
//! Records of one exact-geometry stream, in source form.
//!
//! Scalars are widened to `f64`; lengths stay in metres and parameters in the
//! native parameterisation of their record. Indexes are zero-based ordinals
//! within their section and are checked against the section counts.

use cadmpeg_ir::unknown::part::Cause;

/// Scalar width selected by the stream identity (§8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Precision {
    Single,
    Double,
}

impl Precision {
    pub(crate) const fn width(self) -> usize {
        match self {
            Self::Single => 4,
            Self::Double => 8,
        }
    }

    pub(crate) const fn version(self) -> u32 {
        match self {
            Self::Single => 3,
            Self::Double => 4,
        }
    }
}

pub(crate) type Vec3 = [f64; 3];
pub(crate) type Vec2 = [f64; 2];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExactModel {
    pub(crate) precision: Precision,
    pub(crate) faces: Vec<Face>,
    pub(crate) loops: Vec<Loop>,
    pub(crate) edges: Vec<EdgeCurve>,
    pub(crate) pcurves: Vec<Pcurve>,
    pub(crate) opaque: Vec<OpaqueRecord>,
    pub(crate) unknown_bits: Vec<UnknownBits>,
    pub(crate) unread: Vec<UnreadRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnreadRecord {
    pub(crate) kind: RecordKind,
    pub(crate) index: usize,
    pub(crate) offset: usize,
    pub(crate) record_type: u8,
    pub(crate) cause: Cause,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordKind {
    Surface,
    EmbeddedSurface,
    EdgeCurve,
    Pcurve,
}

impl RecordKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Surface => "face",
            Self::EmbeddedSurface => "embedded B-spline of face",
            Self::EdgeCurve => "edge curve",
            Self::Pcurve => "pcurve",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnknownBits {
    pub(crate) kind: RecordKind,
    pub(crate) index: usize,
    pub(crate) offset: usize,
    pub(crate) flags: u8,
    pub(crate) marker: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpaqueRecord {
    pub(crate) tag: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Face {
    pub(crate) surface: SurfaceRecord,
    pub(crate) loops: Vec<usize>,
    pub(crate) singular_uses: Vec<SingularUse>,
    pub(crate) offset: usize,
    pub(crate) left_out: Option<LeftOutFace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeftOutFace {
    pub(crate) reason: LoopDefect,
    pub(crate) offset: usize,
    pub(crate) edges: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopDefect {
    Marker(i32),
    NoCoedge,
}

/// Geometry of a surface record (§8.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceRecord {
    pub(crate) geometry: SurfaceGeometry,
    /// Embedded B-spline of an analytic surface (§8.10).
    pub(crate) embedded: Option<BsplineSurface>,
}

/// Native surface geometry (§8.4 to §8.9).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceGeometry {
    Plane {
        origin: Vec3,
        u_axis: Vec3,
        v_axis: Vec3,
        normal: Vec3,
    },
    Cylinder {
        origin: Vec3,
        x: Vec3,
        y: Vec3,
        axis: Vec3,
    },
    Cone {
        origin: Vec3,
        x: Vec3,
        y: Vec3,
        axis: Vec3,
        a: f64,
        b: f64,
    },
    Sphere {
        center: Vec3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
    },
    /// The torus of §8.8.
    Torus(Torus),
    /// Rational B-spline surface (§8.9).
    Bspline(BsplineSurface),
    /// A surface type outside §8.3; the payload is kept unread.
    Undefined { surface_type: u8 },
}

/// Torus vectors of §8.8.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Torus {
    pub(crate) origin: Vec3,
    pub(crate) major_cos: Vec3,
    pub(crate) major_sin: Vec3,
    pub(crate) axis: Vec3,
    pub(crate) minor_cos: Vec3,
    pub(crate) minor_axial: Vec3,
    pub(crate) minor_sin: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BsplineSurface {
    pub(crate) rational: bool,
    pub(crate) u_order: usize,
    pub(crate) v_order: usize,
    pub(crate) u_knots: Vec<f64>,
    pub(crate) v_knots: Vec<f64>,
    pub(crate) u_count: usize,
    pub(crate) v_count: usize,
    pub(crate) poles: Vec<[f64; 4]>,
    pub(crate) periodic: [bool; 2],
}

/// One loop record and its coedges (§8.11, §8.12).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Loop {
    pub(crate) face: usize,
    pub(crate) inner: bool,
    pub(crate) coedges: Vec<Coedge>,
    pub(crate) offset: usize,
}

/// One coedge record (§8.12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Coedge {
    pub(crate) edge: Option<usize>,
    pub(crate) orientation: u8,
    pub(crate) pcurve: Option<usize>,
    pub(crate) secondary: Option<usize>,
    pub(crate) offset: usize,
}

/// One singular edge use (§8.13).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SingularUse {
    pub(crate) edge: usize,
    pub(crate) offset: usize,
}

/// One edge curve record (§8.15).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeCurve {
    pub(crate) geometry: CurveGeometry<3>,
    pub(crate) offset: usize,
}

/// One pcurve record (§8.16).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pcurve {
    pub(crate) geometry: CurveGeometry<2>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CurveGeometry<const N: usize> {
    Circle(Conic<N>),
    Ellipse(Conic<N>),
    Composite(Vec<usize>),
    Point([f64; N]),
    Line {
        origin: [f64; N],
        direction: [f64; N],
    },
    Bspline(BsplineCurve<N>),
    Polyline(Vec<[f64; N]>),
    Undefined {
        curve_type: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Conic<const N: usize> {
    pub(crate) center: [f64; N],
    pub(crate) x: [f64; N],
    pub(crate) y: [f64; N],
    /// `t_start`, `t_end`, when flag `0x08` is set.
    pub(crate) range: Option<Vec2>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BsplineCurve<const N: usize> {
    pub(crate) rational: bool,
    pub(crate) order: usize,
    pub(crate) knots: Vec<f64>,
    pub(crate) weighted: Vec<[f64; N]>,
    pub(crate) weights: Vec<f64>,
    /// Range pair, when flag `0x08` is set (pcurves only).
    pub(crate) range: Option<Vec2>,
}
