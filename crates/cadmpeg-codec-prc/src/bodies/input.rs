// SPDX-License-Identifier: Apache-2.0
//! Normalized exact-body input types lowered into neutral CADIR topology.

use cadmpeg_ir::topology::BodyKind;

/// Row-major 3x4 affine matrix (`[[r00, r01, r02, tx], [r10, r11, r12, ty], [r20, r21, r22, tz]]`).
pub(crate) type Affine3 = [[f64; 4]; 3];

/// Row-major 2x3 affine matrix (`[[r00, r01, tx], [r10, r11, ty]]`).
pub(crate) type Affine2 = [[f64; 3]; 2];

/// Context framing for one body being lowered into CADIR millimetres.
#[derive(Debug, Clone)]
pub(crate) struct BodyBuildContext {
    /// Owning PRC stream index used in deterministic entity IDs.
    pub(crate) stream_index: usize,
    /// Owning file-structure index used in deterministic entity IDs.
    pub(crate) file_structure_index: usize,
    /// Owning topological-context index within the file structure.
    pub(crate) context_index: usize,
    /// Body index within the topological context.
    pub(crate) body_index: usize,
    /// Millimetres per model unit (defaults to `1.0`).
    pub(crate) unit_mm: f64,
    /// Scale declared by the owning topological context (`0.0` treated as `1.0`).
    pub(crate) context_scale: f64,
    /// Context tolerance in context units, when positive and finite.
    pub(crate) context_tolerance: Option<f64>,
}

impl BodyBuildContext {
    /// Effective scale multiplying context coordinates into millimetres.
    #[must_use]
    pub(crate) fn coord_scale(&self) -> f64 {
        let unit = if self.unit_mm.is_finite() && self.unit_mm > 0.0 {
            self.unit_mm
        } else {
            1.0
        };
        let ctx_scale = if self.context_scale.is_finite() && self.context_scale > 0.0 {
            self.context_scale
        } else {
            1.0
        };
        let prod = unit * ctx_scale;
        if prod.is_finite() && prod > 0.0 {
            prod
        } else {
            unit
        }
    }

    /// Context tolerance scaled to millimetres, when valid.
    #[must_use]
    pub(crate) fn tolerance_mm(&self) -> Option<f64> {
        let scale = self.coord_scale();
        self.context_tolerance
            .map(|t| t * scale)
            .filter(|t| t.is_finite() && *t > 0.0)
    }

    /// Prefix used for deterministic entity IDs owned by this body.
    #[must_use]
    pub(crate) fn id_prefix(&self) -> String {
        format!(
            "s{}-f{}-c{}-b{}",
            self.stream_index, self.file_structure_index, self.context_index, self.body_index
        )
    }
}

/// Complete normalized representation of one PRC solid, sheet, or wire body.
#[derive(Debug, Clone, Default)]
pub(crate) struct BodyInput {
    /// Explicit kind hint (`Some(BodyKind::Wire)` for wire bodies; `None` classifies via edge balance).
    pub(crate) kind_hint: Option<BodyKind>,
    pub(crate) name: Option<String>,
    pub(crate) vertices: Vec<VertexInput>,
    pub(crate) curves: Vec<CurveInput>,
    pub(crate) pcurves: Vec<PcurveInput>,
    pub(crate) surfaces: Vec<SurfaceInput>,
    /// Shell-level closedness hints indexed by `FaceInput::shell_index`.
    pub(crate) shell_closed: Vec<Option<bool>>,
    /// Connex (region) index for each shell index; defaults to `0` when shorter.
    pub(crate) shell_connex: Vec<usize>,
    pub(crate) faces: Vec<FaceInput>,
    pub(crate) edges: Vec<EdgeInput>,
    pub(crate) wire_edges: Vec<WireEdgeInput>,
    pub(crate) free_vertices: Vec<usize>,
}

/// A unique or averaged-multiple vertex in context units.
#[derive(Debug, Clone)]
pub(crate) struct VertexInput {
    pub(crate) position: [f64; 3],
    pub(crate) tolerance: Option<f64>,
    /// Spread across points of a multiple vertex, used as a tolerance floor when no explicit tolerance exists.
    pub(crate) spread_tolerance: Option<f64>,
}

/// A shared topological edge referencing a 3D curve and bounding vertices.
#[derive(Debug, Clone)]
pub(crate) struct EdgeInput {
    pub(crate) curve: Option<usize>,
    pub(crate) trim: Option<[f64; 2]>,
    pub(crate) start_vertex: Option<usize>,
    pub(crate) end_vertex: Option<usize>,
    pub(crate) tolerance: Option<f64>,
    pub(crate) degenerate: bool,
}

/// A standalone wire edge not belonging to any face loop.
#[derive(Debug, Clone)]
pub(crate) struct WireEdgeInput {
    pub(crate) curve: Option<usize>,
    pub(crate) trim: Option<[f64; 2]>,
    pub(crate) start_vertex: Option<usize>,
    pub(crate) end_vertex: Option<usize>,
    pub(crate) tolerance: Option<f64>,
}

/// One topological face referencing a surface and optional boundary loops.
#[derive(Debug, Clone, Default)]
pub(crate) struct FaceInput {
    pub(crate) shell_index: usize,
    pub(crate) surface: Option<usize>,
    /// `true` when the face normal agrees with the surface natural normal.
    pub(crate) same_sense: bool,
    pub(crate) tolerance: Option<f64>,
    pub(crate) name: Option<String>,
    /// The trim domain the face states, in the declared parameters of its
    /// surface.
    pub(crate) trim: Option<[[f64; 2]; 2]>,
    /// Index into `loops` when explicitly classified by the source.
    pub(crate) outer_loop: Option<usize>,
    /// Whether the source lists a loop for the face, readable or not.
    pub(crate) lists_loops: bool,
    pub(crate) loops: Vec<LoopInput>,
}

/// One boundary loop of a face.
#[derive(Debug, Clone)]
pub(crate) struct LoopInput {
    /// Pole/singularity vertex when this loop carries no coedges.
    pub(crate) vertex_only: Option<usize>,
    pub(crate) coedges: Vec<CoedgeInput>,
}

/// One directed edge use inside a face loop.
#[derive(Debug, Clone)]
pub(crate) struct CoedgeInput {
    /// Index into `BodyInput::edges`. Coedges sharing an index share one CADIR edge.
    pub(crate) edge_index: usize,
    /// `true` when traversal follows the edge curve forward.
    pub(crate) same_sense: bool,
    /// Optional 2D parameter-space curve use on the owning face's surface.
    pub(crate) pcurve: Option<PcurveUseInput>,
}

/// Reference to a 2D pcurve used by a coedge.
#[derive(Debug, Clone)]
pub(crate) struct PcurveUseInput {
    pub(crate) pcurve: usize,
    pub(crate) same_sense: bool,
    pub(crate) isoparametric: Option<bool>,
    pub(crate) interval: Option<[f64; 2]>,
}

/// Affine parameter mapping `s = coeff_a * t + coeff_b` over `interval`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveParam {
    pub(crate) interval: [f64; 2],
    pub(crate) coeff_a: f64,
    pub(crate) coeff_b: f64,
}

/// Surface UV domain, optional axis swap, and affine reparameterization coefficients.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UvParam {
    pub(crate) swap_uv: bool,
    pub(crate) domain: [[f64; 2]; 2],
    pub(crate) u_coeff_a: f64,
    pub(crate) v_coeff_a: f64,
    pub(crate) u_coeff_b: f64,
    pub(crate) v_coeff_b: f64,
}

/// One 3D curve carrier in context units.
#[derive(Debug, Clone)]
pub(crate) struct CurveInput {
    pub(crate) transform: Option<Affine3>,
    pub(crate) param: Option<CurveParam>,
    pub(crate) kind: CurveInputKind,
}

/// Geometry payload of a 3D curve carrier.
#[derive(Debug, Clone)]
pub(crate) enum CurveInputKind {
    Line,
    Circle {
        radius: f64,
    },
    Ellipse {
        rx: f64,
        ry: f64,
    },
    Parabola {
        focal_length: f64,
        parameterization_type: u8,
    },
    Hyperbola {
        semi_axis: f64,
        semi_image_axis: f64,
        parameterization_type: u8,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        poles: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
        closed: bool,
    },
    Polyline {
        points: Vec<[f64; 3]>,
        chord_error: Option<f64>,
    },
    Composite {
        segments: Vec<(usize, bool)>,
    },
    HelixConst {
        origin: [f64; 3],
        direction: [f64; 3],
        start: [f64; 3],
        pitch: f64,
        radius_rate: f64,
        right_handed: bool,
    },
    HelixVariable {
        detail: String,
    },
    Offset {
        base: usize,
        plane_normal: [f64; 3],
        distance: f64,
    },
    OnSurface {
        surface: usize,
        pcurve: usize,
        tolerance: Option<f64>,
    },
    Intersection {
        surface_1: usize,
        surface_2: usize,
        crossings: Vec<[f64; 3]>,
        crossing_params: Vec<f64>,
        chord_error: Option<f64>,
    },
    Transformed {
        base: usize,
        affine: Affine3,
        nonlinear: bool,
    },
    Blend02Boundary {
        surface: usize,
        crossing_points: Vec<[f64; 3]>,
        chord_error: Option<f64>,
    },
    Equation {
        detail: String,
        samples: Option<Vec<[f64; 3]>>,
        tolerance: Option<f64>,
    },
    Degenerate {
        point: [f64; 3],
    },
    Sampled {
        points: Vec<[f64; 3]>,
        tolerance: f64,
        source_kind: &'static str,
    },
    Unsupported {
        source_kind: &'static str,
        detail: String,
    },
}

impl CurveInputKind {
    /// The kind, as loss notes name it.
    pub(crate) const fn name(&self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Circle { .. } => "circle",
            Self::Ellipse { .. } => "ellipse",
            Self::Parabola { .. } => "parabola",
            Self::Hyperbola { .. } => "hyperbola",
            Self::Nurbs { .. } => "NURBS",
            Self::Polyline { .. } => "polyline",
            Self::Composite { .. } => "composite",
            Self::HelixConst { .. } | Self::HelixVariable { .. } => "helix",
            Self::Offset { .. } => "offset",
            Self::OnSurface { .. } => "surface",
            Self::Intersection { .. } => "intersection",
            Self::Transformed { .. } => "transform",
            Self::Blend02Boundary { .. } => "blend boundary",
            Self::Equation { .. } => "equation",
            Self::Degenerate { .. } => "degenerate",
            Self::Sampled { .. } => "sampled",
            Self::Unsupported { .. } => "unsupported",
        }
    }
}

/// One 2D parameter-space curve carrier.
#[derive(Debug, Clone)]
pub(crate) struct PcurveInput {
    pub(crate) transform2d: Option<Affine2>,
    pub(crate) kind: PcurveInputKind,
}

/// Geometry payload of a 2D parameter-space curve.
#[derive(Debug, Clone)]
pub(crate) enum PcurveInputKind {
    Line,
    Circle {
        radius: f64,
    },
    Ellipse {
        rx: f64,
        ry: f64,
    },
    Parabola {
        focal_length: f64,
    },
    Hyperbola {
        semi_axis: f64,
        semi_image_axis: f64,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        poles: Vec<[f64; 2]>,
        weights: Option<Vec<f64>>,
        closed: bool,
    },
    Polyline {
        points: Vec<[f64; 2]>,
    },
    Composite,
    Unsupported {
        source_kind: &'static str,
    },
}

/// One surface carrier in context units.
#[derive(Debug, Clone)]
pub(crate) struct SurfaceInput {
    pub(crate) transform: Option<Affine3>,
    pub(crate) uv_param: Option<UvParam>,
    pub(crate) kind: SurfaceInputKind,
}

/// Largest relative difference between two radii of one rolling ball.
pub(crate) const RADIUS_TOLERANCE: f64 = 1.0e-9;

/// The radius of a rolling ball, in context units.
#[derive(Debug, Clone, Copy)]
pub(crate) enum BallRadius {
    Stated(f64),
    /// The distance from the spine to this curve at the same parameter.
    Through(usize),
}

/// A surface the rolling ball touches.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BallSupport {
    pub(crate) surface: usize,
    /// The ball is on the side against the surface normal.
    pub(crate) reversed: bool,
}

/// Geometry payload of a surface carrier.
#[derive(Debug, Clone)]
pub(crate) enum SurfaceInputKind {
    Plane,
    Cylinder {
        radius: f64,
    },
    Cone {
        radius_at_origin: f64,
        semi_angle: f64,
    },
    Sphere {
        radius: f64,
    },
    Torus {
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        degree_u: u32,
        degree_v: u32,
        knots_u: Vec<f64>,
        knots_v: Vec<f64>,
        poles_u_major: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
        closed_u: bool,
        closed_v: bool,
    },
    Extrusion {
        base_curve: usize,
        sweep_vector: [f64; 3],
    },
    Revolution {
        base_curve: usize,
        origin: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
    },
    Ruled {
        first: usize,
        second: usize,
    },
    FromCurves {
        origin: [f64; 3],
        first: usize,
        second: usize,
    },
    Offset {
        base: usize,
        distance: f64,
    },
    Transformed {
        base: usize,
        affine: Affine3,
        nonlinear: bool,
    },
    Blend {
        source_kind: &'static str,
        detail: String,
    },
    /// Rolling-ball quintic Hermite jet surface (`SURF_Blend03`).
    Blend03 {
        degree: u32,
        stations: Vec<Blend03StationInput>,
        /// Implicit `v` of the second rail; the first rail is `v = 0`.
        v_span: f64,
    },
    Pipe {
        center_curve: usize,
        radius: f64,
    },
    /// Surface swept by a ball of one radius whose centre runs along `spine`
    /// (`SURF_Blend01`, `SURF_Blend02`).
    RollingBall {
        spine: usize,
        radius: BallRadius,
        supports: [Option<BallSupport>; 2],
    },
    Cylindrical {
        base: usize,
        tolerance: Option<f64>,
    },
    Unsupported {
        source_kind: &'static str,
        detail: String,
    },
}

/// One quintic rolling-ball jet station in context units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Blend03StationInput {
    pub(crate) knot: f64,
    pub(crate) multiplicity: u32,
    pub(crate) rail_1: [f64; 3],
    pub(crate) rail_2: [f64; 3],
    pub(crate) center: [f64; 3],
    pub(crate) angle: f64,
    pub(crate) d_rail_1: [f64; 3],
    pub(crate) d_rail_2: [f64; 3],
    pub(crate) d_center: [f64; 3],
    pub(crate) d_angle: f64,
    pub(crate) d2_rail_1: [f64; 3],
    pub(crate) d2_rail_2: [f64; 3],
    pub(crate) d2_center: [f64; 3],
    pub(crate) d2_angle: f64,
}

/// Diagnostics emitted while lowering a body into CADIR.
#[derive(Debug, Clone)]
pub(crate) enum BodyLoss {
    /// A body carried an invalid explicit context scale (non-positive or non-finite).
    InvalidScale(String),
    /// A curve kind has no exact CADIR counterpart and was approximated or left unknown.
    CurveApproximated(String),
    /// A curve could not be admitted into CADIR.
    CurveUnsupported(String),
    /// A surface kind has no exact CADIR counterpart or could not be admitted.
    SurfaceUnsupported(String),
    /// A 2D pcurve could not be lowered into CADIR.
    PcurveUnsupported(String),
    /// A face had no surface or no boundary on an unbounded surface.
    FaceIncomplete(String),
    /// Faces state no orientation in their shell.
    OrientationUnstated(String),
    /// Parameter curves, boundaries or edges rest on a reading of a
    /// parameterization that the stored data does not settle.
    ParameterizationAssumed(String),
    /// A loop could not be ordered or had invalid coedge references.
    LoopMalformed(String),
    /// A body or shell carried an unsupported or empty topology item.
    TopologyMalformed(String),
    /// A wire edge or free vertex was dropped or conflicted with face boundary ownership.
    WireAdjusted(String),
}
