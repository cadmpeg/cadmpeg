// SPDX-License-Identifier: Apache-2.0
//! Records of one exact-geometry stream, in source form.
//!
//! Scalars are widened to `f64`; lengths stay in metres and parameters in the
//! native parameterisation of their record. Indexes are zero-based ordinals
//! within their section and are checked against the section counts.

/// Scalar width selected by the stream identity (§8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Precision {
    /// Exact version 3: `f32` scalars.
    Single,
    /// Exact version 4: `f64` scalars.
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
    /// `O + u·U + v·V`, normal `N`.
    Plane {
        /// `O`.
        origin: Vec3,
        /// `U`.
        u_axis: Vec3,
        /// `V`.
        v_axis: Vec3,
        /// `N`.
        normal: Vec3,
    },
    /// `O + cos(u)·X + sin(u)·Y + v·A`.
    Cylinder {
        /// `O`.
        origin: Vec3,
        /// `X`.
        x: Vec3,
        /// `Y`.
        y: Vec3,
        /// `A`.
        axis: Vec3,
    },
    /// `O + v·A + (a + b·v)·(cos(u)·X + sin(u)·Y)`.
    Cone {
        /// `O`.
        origin: Vec3,
        /// `X`.
        x: Vec3,
        /// `Y`.
        y: Vec3,
        /// `A`.
        axis: Vec3,
        /// `a`.
        a: f64,
        /// `b`.
        b: f64,
    },
    /// `C + cos(v)·(cos(u)·X + sin(u)·Y) + sin(v)·Z`.
    Sphere {
        /// `C`.
        center: Vec3,
        /// `X`.
        x: Vec3,
        /// `Y`.
        y: Vec3,
        /// `Z`.
        z: Vec3,
    },
    /// The torus of §8.8.
    Torus(Torus),
    /// Rational B-spline surface (§8.9).
    Bspline(BsplineSurface),
    /// A surface type outside §8.3; the payload is kept unread.
    Undefined {
        /// `surface_type` head byte.
        surface_type: u8,
    },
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
    /// `C + cos(t)·X + sin(t)·Y` with `|X| = |Y|` (edge curves only).
    Circle(Conic<N>),
    /// `C + cos(t)·X + sin(t)·Y`.
    Ellipse(Conic<N>),
    /// Member indexes of the same section.
    Composite(Vec<usize>),
    /// One point (edge curves only).
    Point([f64; N]),
    /// `O + t·D`, `t` in `[0, 1]`.
    Line {
        /// `O`.
        origin: [f64; N],
        /// `D`.
        direction: [f64; N],
    },
    /// Rational B-spline with homogeneous poles.
    Bspline(BsplineCurve<N>),
    /// Linear interpolation of the points.
    Polyline(Vec<[f64; N]>),
    /// A curve type outside the defined set; the payload is kept unread.
    Undefined {
        /// `curve_type` head byte.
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
