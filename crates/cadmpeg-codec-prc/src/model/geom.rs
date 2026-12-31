// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 14739-1 `FileStructureGeometry` (`306`) and
//! `FileStructureExtraGeometry` (`307`) entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::{
    BoundingBox, ContentPrcBase, ContentSurface, Domain, GraphicsContent, Interval,
    Parameterization, SurfacePlane, Transform2d, Transform3d, UvParameterization,
};

/// `BodyInformation` entry in `GeometrySummary`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BodyInformation {
    pub(crate) body_serial_type: u32,
    pub(crate) tolerance: Option<f64>,
}

/// `GraphicsInformation` entry in `ContextGraphics`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GraphicsInformation {
    pub(crate) element_type: u32,
    /// One entry per element; `None` when the element carries no override.
    pub(crate) elements: Vec<Option<GraphicsContent>>,
}

/// One topological context summary in `FileStructureExtraGeometry`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ExtraGeometryEntry {
    pub(crate) bodies: Vec<BodyInformation>,
    pub(crate) context_graphics: Vec<GraphicsInformation>,
}

/// Complete `PRC_TYPE_ASM_FileStructureExtraGeometry` (`307`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureExtraGeometry {
    pub(crate) base: ContentPrcBase,
    pub(crate) entries: Vec<ExtraGeometryEntry>,
    pub(crate) user_data_bits: u32,
}

/// Base attributes carried by exact-geometry curves.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ContentCurve {
    pub(crate) base: Option<ContentPrcBase>,
    pub(crate) cad_id: Option<u32>,
    pub(crate) extend_type: u32,
    pub(crate) is_3d: bool,
}

/// Curve transform carrier (2D for parameter curves, 3D for space curves).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CurveTransform {
    /// Two-dimensional affine transform on a parameter curve.
    D2(Transform2d),
    /// Three-dimensional affine transform on a space curve.
    D3(Transform3d),
}

/// `PRC_TYPE_MATH_FCT_1D_*` (`902`–`906`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MathFn1d {
    Polynom {
        coefficients: Vec<f64>,
    },
    Trigonometric {
        dc_offset: f64,
        freq: f64,
        phi: f64,
        amplitude: f64,
    },
    Fraction {
        numerator: Box<MathFn1d>,
        denominator: Box<MathFn1d>,
    },
    ArctanCos {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        e: f64,
    },
    Combination {
        functions: Vec<(f64, MathFn1d)>,
    },
}

/// `PRC_TYPE_MATH_FCT_3D_*` (`911`–`912`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MathFn3d {
    /// Optional empty `ROOT` transform node.
    Root,
    /// Column-major 3x3 linear matrix and translation vector.
    Linear {
        matrix: [f64; 9],
        translation: [f64; 3],
    },
    /// Composite nonlinear 3D mapping.
    NonLinear {
        left: Box<MathFn3d>,
        right: Box<MathFn3d>,
        d2: f64,
        reserved_double: f64,
        reserved_int: [i32; 3],
    },
}

/// One crossing sample on a `CRV_Intersection` (`21`) curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct IntersectionCrossing {
    pub(crate) position: [f64; 3],
    pub(crate) uv_1: [f64; 2],
    pub(crate) uv_2: [f64; 2],
    pub(crate) tangent: [f64; 3],
    pub(crate) param: f64,
    pub(crate) scale: f64,
    pub(crate) flags: u8,
}

/// One station inside a `SURF_Blend03` (`79`) rolling-ball jet surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Blend03Station {
    pub(crate) parameter: f64,
    pub(crate) multiplicity: i32,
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

/// Exact curve carrier (`12`–`26`) referenced by 1-based context-scoped IDs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Curve {
    Line {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
    },
    Circle {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        radius: f64,
    },
    Ellipse {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        radius_at_x: f64,
        radius_at_y: f64,
    },
    Parabola {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        focal_length: f64,
        parametrization_type: u8,
    },
    Hyperbola {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        semi_axis: f64,
        semi_image_axis: f64,
        parametrization_type: u8,
    },
    Nurbs {
        content: ContentCurve,
        is_rational: bool,
        degree: u32,
        /// Raw control points: `(x, y, z, w)` where homogeneous coordinates are
        /// stored verbatim when `is_rational` is true (`z = 0.0` for 2D).
        control_points: Vec<[f64; 4]>,
        knots: Vec<f64>,
        knot_type: u32,
        curve_form: u32,
    },
    PolyLine {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        points: Vec<[f64; 3]>,
    },
    Composite {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        /// `(curve_ref, same_sense)` pairs; `None` denotes `ROOT`.
        curves: Vec<(Option<u32>, bool)>,
        is_closed: bool,
    },
    OnSurf {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        tolerance: f64,
        curve_uv: Option<u32>,
        surface: Option<u32>,
        uv_domain: Domain,
    },
    Offset {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        base_curve: Option<u32>,
        offset_direction: [f64; 3],
        offset_distance: f64,
    },
    HelixConst {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        right_handed: bool,
        start: [f64; 3],
        origin: [f64; 3],
        direction: [f64; 3],
        pitch: f64,
        radius_evolution: f64,
    },
    HelixVariable {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        right_handed: bool,
        start: [f64; 3],
        unit_z: [f64; 3],
        unit_u: [f64; 3],
        reserved: [f64; 4],
        radius_law: MathFn1d,
        z_law: MathFn1d,
        theta_law: MathFn1d,
    },
    Intersection {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        surface_1: Option<u32>,
        surface_2: Option<u32>,
        sense_1: bool,
        sense_2: bool,
        sense_cross: bool,
        crossings: Vec<IntersectionCrossing>,
        start_limit: [f64; 3],
        start_limit_type: u32,
        end_limit: [f64; 3],
        end_limit_type: u32,
        chord_error: f64,
        angle_error: f64,
        param_respected: bool,
    },
    Equation {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        interval: Interval,
        fx: MathFn1d,
        fy: MathFn1d,
        fz: Option<MathFn1d>,
    },
    Transform {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        base_curve: Option<u32>,
        math_fn: MathFn3d,
    },
    Blend02Boundary {
        content: ContentCurve,
        transform: Option<CurveTransform>,
        param: Parameterization,
        surface: Option<u32>,
        bound: i32,
        crossing_points: Vec<[f64; 3]>,
        chord_error: f64,
        angle_error: f64,
        bound_surface: Option<u32>,
        sense_bound_surface: bool,
        intersection_order: bool,
        sense_intersection_order: bool,
        base_parameter: f64,
        base_scale: f64,
        start_limit_point: [f64; 3],
        start_limit_type: u32,
        end_limit_point: [f64; 3],
        end_limit_type: u32,
    },
}

/// Exact surface carrier (`77`–`94`) referenced by 1-based context-scoped IDs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Surface {
    Plane(SurfacePlane),
    Cylinder {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        radius: f64,
    },
    Cone {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        bottom_radius: f64,
        semi_angle: f64,
    },
    Sphere {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        radius: f64,
    },
    Torus {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        content: ContentSurface,
        is_rational: bool,
        degree_u: u32,
        degree_v: u32,
        count_u: usize,
        count_v: usize,
        /// U-major poles `(x, y, z, w)`; homogeneous when `is_rational` is true.
        control_points: Vec<[f64; 4]>,
        knots_u: Vec<f64>,
        knots_v: Vec<f64>,
        knot_type: u32,
        surface_form: u32,
    },
    Revolution {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        tolerance: f64,
        origin: [f64; 3],
        x_dir: [f64; 3],
        y_dir: [f64; 3],
        base_curve: Option<u32>,
    },
    Extrusion {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        sweep_vector: [f64; 3],
        base_curve: Option<u32>,
    },
    Ruled {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        first_curve: Option<u32>,
        second_curve: Option<u32>,
    },
    Cylindrical {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        base_surface: Option<u32>,
        tolerance: f64,
    },
    Offset {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        base_surface: Option<u32>,
        offset_distance: f64,
    },
    Pipe {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        center_curve: Option<u32>,
        origin_curve: Option<u32>,
        radius: f64,
    },
    FromCurves {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        origin: [f64; 3],
        first_curve: Option<u32>,
        second_curve: Option<u32>,
    },
    Blend01 {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        center_curve: Option<u32>,
        origin_curve: Option<u32>,
        tangent_curve: Option<u32>,
    },
    Blend02 {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        bound_surface_0: Option<u32>,
        bound_curve_0: Option<u32>,
        bound_surface_1: Option<u32>,
        bound_curve_1: Option<u32>,
        center_curve: Option<u32>,
        center_curve_sense: bool,
        bound_surface_0_sense: bool,
        bound_surface_1_sense: bool,
        radius_0: f64,
        radius_1: f64,
        cliff_surface_0: Option<u32>,
        cliff_surface_1: Option<u32>,
        param_type: u8,
    },
    Blend03 {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        stations: Vec<Blend03Station>,
        rail_2_parameter_v: f64,
        trim_v_min: f64,
        trim_v_max: f64,
        reserved_int: [i32; 6],
        reserved_char: [u8; 3],
        supplemental_doubles: Vec<f64>,
    },
    Transform {
        content: ContentSurface,
        transform: Option<Transform3d>,
        uv: UvParameterization,
        base_surface: Option<u32>,
        math_fn: MathFn3d,
    },
}

/// Base attributes carried by exact topology items.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct BaseTopology {
    pub(crate) base: Option<ContentPrcBase>,
    pub(crate) cad_id: Option<u32>,
}

/// Plain topology entity (`143`–`151`). Child references are 1-based indices
/// into the owning [`TopoContext::plain_tables`] arena (`None` = `ROOT`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TopoItem {
    Empty,
    MultipleVertex {
        base: BaseTopology,
        points: Vec<[f64; 3]>,
    },
    UniqueVertex {
        base: BaseTopology,
        point: [f64; 3],
        tolerance: Option<f64>,
    },
    WireEdge {
        base: BaseTopology,
        curve_3d: Option<u32>,
        domain: Option<Interval>,
    },
    Edge {
        base: BaseTopology,
        curve_3d: Option<u32>,
        domain: Option<Interval>,
        start_vertex: Option<u32>,
        end_vertex: Option<u32>,
        tolerance: Option<f64>,
    },
    CoEdge {
        base: BaseTopology,
        edge: Option<u32>,
        curve_uv: Option<u32>,
        orientation_with_loop: u8,
        orientation_uv_with_loop: u8,
    },
    Loop {
        base: BaseTopology,
        orientation_with_surface: u8,
        /// `(coedge_ref, neighbor_index)` pairs.
        coedges: Vec<(Option<u32>, u32)>,
    },
    Face {
        base: BaseTopology,
        surface: Option<u32>,
        trim_domain: Option<Domain>,
        tolerance: Option<f64>,
        outer_loop_index: Option<i32>,
        loops: Vec<Option<u32>>,
    },
    Shell {
        base: BaseTopology,
        is_closed: bool,
        faces: Vec<(Option<u32>, u8)>,
    },
    Connex {
        base: BaseTopology,
        shells: Vec<Option<u32>>,
    },
}

/// Context-scoped 1-based reference tables populated while reading plain
/// exact geometry in a [`TopoContext`].
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PlainGeomTables {
    /// Indexed by `ref_id - 1` for `PtrTopology`.
    pub(crate) topo_items: Vec<TopoItem>,
    /// Indexed by `ref_id - 1` for `PtrSurface`.
    pub(crate) surfaces: Vec<Surface>,
    /// Indexed by `ref_id - 1` for `PtrCurve`.
    pub(crate) curves: Vec<Curve>,
}

/// A compressed body as the compressed B-rep reader leaves it.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct CompressedBrepBody {
    pub(crate) tolerance: f64,
    /// Decoded `PRC_TYPE_TOPO_BrepDataCompress` payload.
    pub(crate) brep: Option<Box<crate::model::geomz::CompressedBrep>>,
    /// Decoded `PRC_TYPE_TOPO_SingleWireBodyCompress` payload.
    pub(crate) wire: Option<Box<crate::model::geomz::CompressedWire>>,
    /// Bit position after the body.
    pub(crate) raw_bit_end: Option<usize>,
}

/// Exact topology body (`153`–`157`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TopoBody {
    SingleWire {
        base: BaseTopology,
        serial_id: u32,
        bbox_behavior: u8,
        bbox: Option<BoundingBox>,
        wire_edge_ref: Option<u32>,
    },
    BrepData {
        base: BaseTopology,
        serial_id: u32,
        bbox_behavior: u8,
        bbox: Option<BoundingBox>,
        connex_refs: Vec<Option<u32>>,
    },
    SingleWireCompressed(CompressedBrepBody),
    BrepDataCompressed(CompressedBrepBody),
}

impl TopoBody {
    /// Whether the file states the order of the body's faces, which the faces
    /// of a mesh and the face indices of a reference count in. A compressed
    /// shell whose `is_iso` flags do not match its stored faces leaves it open.
    pub(crate) fn states_face_order(&self) -> bool {
        let Self::BrepDataCompressed(body) = self else {
            return true;
        };
        body.brep.as_ref().is_none_or(|brep| {
            brep.connexes
                .iter()
                .flat_map(|connex| &connex.shells)
                .all(|shell| shell.shell_order.is_some())
        })
    }
}

/// `PRC_TYPE_TOPO_Context` (`141`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TopoContext {
    pub(crate) base: ContentPrcBase,
    pub(crate) behaviour: i8,
    pub(crate) granularity: f64,
    pub(crate) tolerance: f64,
    pub(crate) smallest_thickness: Option<f64>,
    pub(crate) scale: Option<f64>,
    pub(crate) bodies: Vec<TopoBody>,
    /// Pre-order 1-based reference tables shared across all plain bodies in this context.
    pub(crate) plain_tables: PlainGeomTables,
}

/// Complete `PRC_TYPE_ASM_FileStructureGeometry` (`306`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureGeometry {
    pub(crate) base: ContentPrcBase,
    pub(crate) contexts: Vec<TopoContext>,
    pub(crate) user_data_bits: u32,
    /// Set when reading stopped early at an unsupported or compressed body,
    /// describing the unread tail.
    pub(crate) partial_stop: Option<String>,
}
