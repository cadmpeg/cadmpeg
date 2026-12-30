// SPDX-License-Identifier: Apache-2.0
//! Linear, conic, spline, polyline, helix, multiline, and wipeout entities.

pub(crate) mod map;
pub(crate) mod parse;
pub(crate) mod spline;

/// Parsed `LINE` (`0x13`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LineEntity {
    pub(crate) start: [f64; 3],
    pub(crate) end: [f64; 3],
    pub(crate) thickness: f64,
    pub(crate) extrusion: [f64; 3],
}

/// Parsed `POINT` (`0x1B`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PointEntity {
    pub(crate) position: [f64; 3],
    pub(crate) thickness: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) x_angle: f64,
}

/// Parsed `RAY` (`0x28`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RayEntity {
    pub(crate) origin: [f64; 3],
    pub(crate) direction: [f64; 3],
}

/// Parsed `XLINE` (`0x29`) infinite line entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct XlineEntity {
    pub(crate) origin: [f64; 3],
    pub(crate) direction: [f64; 3],
}

/// Parsed `CIRCLE` (`0x12`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CircleEntity {
    pub(crate) center_ocs: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) thickness: f64,
    pub(crate) extrusion: [f64; 3],
}

/// Parsed `ARC` (`0x11`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ArcEntity {
    pub(crate) center_ocs: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) thickness: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) start_angle: f64,
    pub(crate) end_angle: f64,
}

/// Parsed `ELLIPSE` (`0x23`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EllipseEntity {
    pub(crate) center: [f64; 3],
    pub(crate) major_axis: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) axis_ratio: f64,
    pub(crate) start_param: f64,
    pub(crate) end_param: f64,
}

/// Parsed `SPLINE` (`0x24`) definition (shared with `HELIX` base curve).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SplineData {
    Control {
        degree: u32,
        rational: bool,
        closed: bool,
        periodic: bool,
        knot_tol: f64,
        ctrl_tol: f64,
        knots: Vec<f64>,
        ctrl_pts: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
    },
    Fit {
        degree: u32,
        knot_param: u32,
        spline_flags: u32,
        fit_tol: f64,
        beg_tangent: [f64; 3],
        end_tangent: [f64; 3],
        fit_pts: Vec<[f64; 3]>,
    },
}

/// Parsed `SPLINE` (`0x24`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SplineEntity {
    pub(crate) data: SplineData,
}

/// Parsed `HELIX` (`AcDbHelix`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelixEntity {
    pub(crate) spline: SplineData,
    pub(crate) major_version: u32,
    pub(crate) maint_version: u32,
    pub(crate) axis_base_pt: [f64; 3],
    pub(crate) start_pt: [f64; 3],
    pub(crate) axis_vector: [f64; 3],
    pub(crate) top_radius: f64,
    pub(crate) turns: f64,
    pub(crate) turn_height: f64,
    pub(crate) handedness: bool,
    pub(crate) constraint_type: u8,
}

/// Parsed `LWPOLYLINE` (`0x4D`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LwPolylineEntity {
    pub(crate) flags: u16,
    pub(crate) const_width: f64,
    pub(crate) elevation: f64,
    pub(crate) thickness: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) points: Vec<[f64; 2]>,
    pub(crate) bulges: Vec<f64>,
    pub(crate) vertex_ids: Vec<u32>,
    pub(crate) widths: Vec<[f64; 2]>,
}

impl LwPolylineEntity {
    pub(crate) const fn is_closed(&self) -> bool {
        (self.flags & 512) != 0
    }
}

/// Owned child vertex handles shared by `POLYLINE_*` headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedVertices {
    /// R13–R2000 linked chain bounded by `(first_vertex, last_vertex)`.
    Chain { first: u64, last: u64, seqend: u64 },
    /// R2004+ explicit owned handle list.
    List { handles: Vec<u64>, seqend: u64 },
}

/// Parsed `POLYLINE_2D` (`0x0F`) header entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Polyline2dEntity {
    pub(crate) flags: u16,
    pub(crate) curve_type: u16,
    pub(crate) start_width: f64,
    pub(crate) end_width: f64,
    pub(crate) thickness: f64,
    pub(crate) elevation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) vertices: OwnedVertices,
}

/// Parsed `VERTEX_2D` (`0x0A`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Vertex2dEntity {
    pub(crate) flags: u8,
    pub(crate) point_ocs: [f64; 3],
    pub(crate) start_width: f64,
    pub(crate) end_width: f64,
    pub(crate) bulge: f64,
    pub(crate) id: u32,
    pub(crate) tangent_dir: f64,
}

/// Parsed `POLYLINE_3D` (`0x10`) header entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Polyline3dEntity {
    pub(crate) curve_type: u8,
    pub(crate) flags: u8,
    pub(crate) vertices: OwnedVertices,
}

/// Parsed `VERTEX_3D` (`0x0B`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Vertex3dEntity {
    pub(crate) flags: u8,
    pub(crate) point: [f64; 3],
}

/// Per-offset-line parameters stored at each `MLINE` vertex.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MlineLineParams {
    pub(crate) seg_params: Vec<f64>,
    pub(crate) area_fill_params: Vec<f64>,
}

/// One vertex of an `MLINE` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MlineVertex {
    pub(crate) point: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) miter: [f64; 3],
    pub(crate) lines: Vec<MlineLineParams>,
}

/// Parsed `MLINE` (`0x2F`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MlineEntity {
    pub(crate) scale: f64,
    pub(crate) justification: u8,
    pub(crate) base_point: [f64; 3],
    pub(crate) extrusion: [f64; 3],
    pub(crate) flags: u16,
    pub(crate) num_lines: u8,
    pub(crate) vertices: Vec<MlineVertex>,
    pub(crate) style_handle: Option<u64>,
}

/// Parsed `WIPEOUT` (`AcDbWipeout`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WipeoutEntity {
    pub(crate) class_version: u32,
    pub(crate) origin: [f64; 3],
    pub(crate) uvec: [f64; 3],
    pub(crate) vvec: [f64; 3],
    pub(crate) image_size: [f64; 2],
    pub(crate) display_props: u16,
    pub(crate) clipping: bool,
    pub(crate) brightness: u8,
    pub(crate) contrast: u8,
    pub(crate) fade: u8,
    pub(crate) clip_mode: bool,
    pub(crate) clip_boundary_type: u16,
    pub(crate) clip_verts: Vec<[f64; 2]>,
    pub(crate) imagedef_handle: Option<u64>,
    pub(crate) imagedef_reactor_handle: Option<u64>,
}
