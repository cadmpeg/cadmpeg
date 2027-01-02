// SPDX-License-Identifier: Apache-2.0
//! Family sketches, curves, planes, reference planes, dimensions, labels,
//! alignments, and closed-loop assembly.

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::numeric::planar::rings::{loop_crosses_itself, loops_cross};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::{BTreeSet, HashSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_ir::design::regions::chains;

use crate::reader::{GraphObject, ObjectGraph};
use crate::value::FieldValue;

/// Maximum curve count allowed when chaining a single sketch.
// resource-cap: MAX_SKETCH_CURVES = 2
const MAX_SKETCH_CURVES: usize = 4_096;
/// Tolerance for checking whether a curve lies on its sketch plane (feet).
const PLANE_TOLERANCE_FT: f64 = 1.0e-4;
/// Tolerance for joining consecutive sketch curve endpoints (feet).
const JOIN_TOLERANCE_FT: f64 = 1.0e-4;
/// Tolerance for orthonormal frame axis validation.
const FRAME_TOLERANCE: f64 = 1.0e-5;
/// Maximum allowed magnitude for an arc or ellipse parameter bound (radians).
// resource-cap: MAX_PARAM_ANGLE = 2
const MAX_PARAM_ANGLE: f64 = 1.0e6;
/// Tolerance for checking whether a plane normal aligns with `-Z`.
const DOWN_AXIS_TOL: f64 = 1.0e-3;
/// Angular step for polygon approximations used in loop nesting tests.
const POLY_STEP_RAD: f64 = PI / 32.0;
/// Tolerance for checking profile coordinates lie on `z = 0` (feet).
const PLANE_FLAT_TOL_FT: f64 = 1.0e-6;
/// Tolerance for comparing curve angular parameter spans (radians).
const PARAM_ANGLE_TOL_RAD: f64 = 1.0e-9;

pub(crate) type Vec2 = [f64; 2];
pub(crate) type Vec3 = [f64; 3];

/// Orthonormal coordinate frame in family coordinates (feet).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlaneFrame {
    pub(crate) origin: Vec3,
    pub(crate) x_axis: Vec3,
    pub(crate) y_axis: Vec3,
    pub(crate) z_axis: Vec3,
    pub(crate) raw_z: Vec3,
    pub(crate) flip_z: bool,
}

impl PlaneFrame {
    /// Returns a copy with `z_axis` negated (preserving `raw_z` and `flip_z`).
    pub(crate) fn with_reversed_normal(self) -> Self {
        Self {
            z_axis: [-self.z_axis[0], -self.z_axis[1], -self.z_axis[2]],
            ..self
        }
    }

    /// Maps a 2D point `(u, v)` and normal offset `w` (feet) into 3D family space.
    pub(crate) fn world_point(&self, uv: Vec2, w: f64) -> Vec3 {
        [
            self.origin[0] + uv[0] * self.x_axis[0] + uv[1] * self.y_axis[0] + w * self.z_axis[0],
            self.origin[1] + uv[0] * self.x_axis[1] + uv[1] * self.y_axis[1] + w * self.z_axis[1],
            self.origin[2] + uv[0] * self.x_axis[2] + uv[1] * self.y_axis[2] + w * self.z_axis[2],
        ]
    }

    /// Projects a 3D point onto `(u, v)` and signed distance `w` along `z_axis`.
    pub(crate) fn project_point(&self, p: Vec3) -> (Vec2, f64) {
        let rel = sub3(p, self.origin);
        (
            [dot3(rel, self.x_axis), dot3(rel, self.y_axis)],
            dot3(rel, self.z_axis),
        )
    }

    /// Projects a 3D vector onto `(u, v)` and signed component `w` along `z_axis`.
    pub(crate) fn project_vector(&self, v: Vec3) -> (Vec2, f64) {
        (
            [dot3(v, self.x_axis), dot3(v, self.y_axis)],
            dot3(v, self.z_axis),
        )
    }

    /// True when the effective normal (after `m_flipZ`) points along `-Z`.
    pub(crate) fn is_down_facing(&self) -> bool {
        self.z_axis[0].abs() < DOWN_AXIS_TOL
            && self.z_axis[1].abs() < DOWN_AXIS_TOL
            && (self.z_axis[2] + 1.0).abs() < DOWN_AXIS_TOL
    }
}

/// One parsed `SketchPlane` record.
#[derive(Debug, Clone)]
pub(crate) struct SketchPlaneRecord {
    pub(crate) frame: PlaneFrame,
}

/// One parsed `ProfileRefPlane` record (used by sweeps and swept blends).
#[derive(Debug, Clone)]
pub(crate) struct ProfileRefPlaneRecord {
    pub(crate) attachment_point: Vec3,
    pub(crate) x_axis: Vec3,
    pub(crate) y_axis: Vec3,
}

/// One parsed `RefPlane` datum record.
#[derive(Debug, Clone)]
pub(crate) struct RefPlaneRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) free_end: Vec3,
    pub(crate) bubble_end: Vec3,
    pub(crate) cut_vec: Vec3,
    pub(crate) ref_name_code: Option<i64>,
    pub(crate) defines_origin: bool,
    pub(crate) defines_wall_closure: bool,
}

/// A 3D curve stored in family coordinates (feet).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Curve3 {
    Line {
        from: Vec3,
        to: Vec3,
    },
    Arc {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
        start: f64,
        end: f64,
        is_full_circle: bool,
    },
    Ellipse {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        x_len: f64,
        y_len: f64,
        start: f64,
        end: f64,
        is_full_ellipse: bool,
    },
    NurbsSpline {
        degree: u32,
        closed: bool,
        rational: bool,
        control_points: Vec<([f64; 3], f64)>,
        knots: Vec<f64>,
    },
    HermiteSpline {
        points: Vec<Vec3>,
        tangents: Vec<Vec3>,
        params: Vec<f64>,
    },
}

impl Curve3 {
    /// Evaluates the curve at normalized fraction `s` in `[0, 1]`.
    pub(crate) fn point_at(&self, s: f64) -> Option<Vec3> {
        match self {
            Self::Line { from, to } => Some([
                from[0] + s * (to[0] - from[0]),
                from[1] + s * (to[1] - from[1]),
                from[2] + s * (to[2] - from[2]),
            ]),
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                ..
            } => {
                let t = start + s * (end - start);
                let (sin, cos) = (libm::sin(t), libm::cos(t));
                Some([
                    center[0] + radius * (cos * x_axis[0] + sin * y_axis[0]),
                    center[1] + radius * (cos * x_axis[1] + sin * y_axis[1]),
                    center[2] + radius * (cos * x_axis[2] + sin * y_axis[2]),
                ])
            }
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                ..
            } => {
                let t = start + s * (end - start);
                let (sin, cos) = (libm::sin(t), libm::cos(t));
                Some([
                    center[0] + x_len * cos * x_axis[0] + y_len * sin * y_axis[0],
                    center[1] + x_len * cos * x_axis[1] + y_len * sin * y_axis[1],
                    center[2] + x_len * cos * x_axis[2] + y_len * sin * y_axis[2],
                ])
            }
            Self::NurbsSpline { control_points, .. } => {
                if control_points.is_empty() {
                    return None;
                }
                if s <= 0.0 {
                    return Some(control_points[0].0);
                }
                if s >= 1.0 {
                    return Some(control_points.last()?.0);
                }
                let p0 = control_points[0].0;
                let p1 = control_points.last()?.0;
                Some([
                    p0[0] + s * (p1[0] - p0[0]),
                    p0[1] + s * (p1[1] - p0[1]),
                    p0[2] + s * (p1[2] - p0[2]),
                ])
            }
            Self::HermiteSpline { points, .. } => {
                if points.is_empty() {
                    return None;
                }
                if s <= 0.0 {
                    return Some(points[0]);
                }
                if s >= 1.0 {
                    return Some(*points.last()?);
                }
                let p0 = points[0];
                let p1 = *points.last()?;
                Some([
                    p0[0] + s * (p1[0] - p0[0]),
                    p0[1] + s * (p1[1] - p0[1]),
                    p0[2] + s * (p1[2] - p0[2]),
                ])
            }
        }
    }

    /// Projects this curve into `frame`'s local XY coordinates (feet).
    pub(crate) fn to_plane(&self, frame: &PlaneFrame) -> Result<Curve2, String> {
        match self {
            Self::Line { from, to } => {
                let (a, wa) = frame.project_point(*from);
                let (b, wb) = frame.project_point(*to);
                if wa.abs() > PLANE_TOLERANCE_FT || wb.abs() > PLANE_TOLERANCE_FT {
                    return Err("line lies off sketch plane".to_owned());
                }
                Ok(Curve2::Line { from: a, to: b })
            }
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                is_full_circle,
            } => {
                let (c, wc) = frame.project_point(*center);
                let (x, wx) = frame.project_vector(*x_axis);
                let (y, wy) = frame.project_vector(*y_axis);
                if wc.abs() > PLANE_TOLERANCE_FT
                    || wx.abs() > PLANE_TOLERANCE_FT
                    || wy.abs() > PLANE_TOLERANCE_FT
                {
                    return Err("arc lies off sketch plane".to_owned());
                }
                Ok(Curve2::Arc {
                    center: c,
                    x_axis: x,
                    y_axis: y,
                    radius: *radius,
                    start: *start,
                    end: *end,
                    is_full_circle: *is_full_circle,
                })
            }
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                is_full_ellipse,
            } => {
                let (c, wc) = frame.project_point(*center);
                let (x, wx) = frame.project_vector(*x_axis);
                let (y, wy) = frame.project_vector(*y_axis);
                if wc.abs() > PLANE_TOLERANCE_FT
                    || wx.abs() > PLANE_TOLERANCE_FT
                    || wy.abs() > PLANE_TOLERANCE_FT
                {
                    return Err("ellipse lies off sketch plane".to_owned());
                }
                Ok(Curve2::Ellipse {
                    center: c,
                    x_axis: x,
                    y_axis: y,
                    x_len: *x_len,
                    y_len: *y_len,
                    start: *start,
                    end: *end,
                    is_full_ellipse: *is_full_ellipse,
                })
            }
            Self::NurbsSpline { .. } => {
                Err("nurbs spline profile curve unsupported for analytic loop".to_owned())
            }
            Self::HermiteSpline { .. } => {
                Err("hermite spline profile curve unsupported for analytic loop".to_owned())
            }
        }
    }

    /// Maps a curve lying on `z = 0` into `frame` (used for profile families).
    pub(crate) fn place_flat(&self, frame: &PlaneFrame) -> Result<Self, String> {
        let map_pt = |p: Vec3| -> Result<Vec3, String> {
            if p[2].abs() > PLANE_FLAT_TOL_FT {
                return Err("profile curve leaves z=0 plane".to_owned());
            }
            Ok(frame.world_point([p[0], p[1]], 0.0))
        };
        let map_vec = |v: Vec3| -> Result<Vec3, String> {
            if v[2].abs() > PLANE_FLAT_TOL_FT {
                return Err("profile curve axis leaves z=0 plane".to_owned());
            }
            Ok([
                v[0] * frame.x_axis[0] + v[1] * frame.y_axis[0],
                v[0] * frame.x_axis[1] + v[1] * frame.y_axis[1],
                v[0] * frame.x_axis[2] + v[1] * frame.y_axis[2],
            ])
        };
        match self {
            Self::Line { from, to } => Ok(Self::Line {
                from: map_pt(*from)?,
                to: map_pt(*to)?,
            }),
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                is_full_circle,
            } => Ok(Self::Arc {
                center: map_pt(*center)?,
                x_axis: map_vec(*x_axis)?,
                y_axis: map_vec(*y_axis)?,
                radius: *radius,
                start: *start,
                end: *end,
                is_full_circle: *is_full_circle,
            }),
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                is_full_ellipse,
            } => Ok(Self::Ellipse {
                center: map_pt(*center)?,
                x_axis: map_vec(*x_axis)?,
                y_axis: map_vec(*y_axis)?,
                x_len: *x_len,
                y_len: *y_len,
                start: *start,
                end: *end,
                is_full_ellipse: *is_full_ellipse,
            }),
            Self::NurbsSpline { .. } | Self::HermiteSpline { .. } => {
                Err("spline profile family curve placement unsupported".to_owned())
            }
        }
    }
}

/// A 2D curve in sketch-plane coordinates (feet).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Curve2 {
    Line {
        from: Vec2,
        to: Vec2,
    },
    Arc {
        center: Vec2,
        x_axis: Vec2,
        y_axis: Vec2,
        radius: f64,
        start: f64,
        end: f64,
        is_full_circle: bool,
    },
    Ellipse {
        center: Vec2,
        x_axis: Vec2,
        y_axis: Vec2,
        x_len: f64,
        y_len: f64,
        start: f64,
        end: f64,
        is_full_ellipse: bool,
    },
}

impl Curve2 {
    /// Evaluates the curve at normalized fraction `s` in `[0, 1]`.
    pub(crate) fn point_at(&self, s: f64) -> Vec2 {
        match self {
            Self::Line { from, to } => [
                from[0] + s * (to[0] - from[0]),
                from[1] + s * (to[1] - from[1]),
            ],
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                ..
            } => {
                let t = start + s * (end - start);
                let (sin, cos) = (libm::sin(t), libm::cos(t));
                [
                    center[0] + radius * (cos * x_axis[0] + sin * y_axis[0]),
                    center[1] + radius * (cos * x_axis[1] + sin * y_axis[1]),
                ]
            }
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                ..
            } => {
                let t = start + s * (end - start);
                let (sin, cos) = (libm::sin(t), libm::cos(t));
                [
                    center[0] + x_len * cos * x_axis[0] + y_len * sin * y_axis[0],
                    center[1] + x_len * cos * x_axis[1] + y_len * sin * y_axis[1],
                ]
            }
        }
    }

    pub(crate) fn start_point(&self) -> Vec2 {
        self.point_at(0.0)
    }

    pub(crate) fn end_point(&self) -> Vec2 {
        self.point_at(1.0)
    }

    pub(crate) fn reversed(&self) -> Self {
        match self {
            Self::Line { from, to } => Self::Line {
                from: *to,
                to: *from,
            },
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                is_full_circle,
            } => Self::Arc {
                center: *center,
                x_axis: *x_axis,
                y_axis: *y_axis,
                radius: *radius,
                start: *end,
                end: *start,
                is_full_circle: *is_full_circle,
            },
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                is_full_ellipse,
            } => Self::Ellipse {
                center: *center,
                x_axis: *x_axis,
                y_axis: *y_axis,
                x_len: *x_len,
                y_len: *y_len,
                start: *end,
                end: *start,
                is_full_ellipse: *is_full_ellipse,
            },
        }
    }

    /// Exact contribution to signed area `0.5 * ∮ (x dy - y dx)`.
    pub(crate) fn signed_area_term(&self) -> f64 {
        match self {
            Self::Line { from, to } => 0.5 * (from[0] * to[1] - to[0] * from[1]),
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                ..
            } => {
                let p0 = self.start_point();
                let p1 = self.end_point();
                let turn = x_axis[0] * y_axis[1] - x_axis[1] * y_axis[0];
                0.5 * (center[0] * (p1[1] - p0[1]) - center[1] * (p1[0] - p0[0])
                    + radius * radius * turn * (end - start))
            }
            Self::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                ..
            } => {
                let p0 = self.start_point();
                let p1 = self.end_point();
                let turn = x_axis[0] * y_axis[1] - x_axis[1] * y_axis[0];
                0.5 * (center[0] * (p1[1] - p0[1]) - center[1] * (p1[0] - p0[0])
                    + x_len * y_len * turn * (end - start))
            }
        }
    }

    /// Pushes the curve as sides of a planar loop: a line and a circular arc
    /// as they are, an ellipse as chords. Returns how far the sides leave the
    /// curve.
    fn push_sides(&self, out: &mut Vec<PlanarSegment>) -> f64 {
        let chord = |from: f64, to: f64| PlanarSegment::Line {
            start: Point2::from(self.point_at(from)),
            end: Point2::from(self.point_at(to)),
        };
        match self {
            Self::Line { .. } => out.push(chord(0.0, 1.0)),
            Self::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                ..
            } => {
                if let Some(radius) = PositiveLength::new(*radius) {
                    let turn = (x_axis[0] * y_axis[1] - x_axis[1] * y_axis[0]).signum();
                    let base = x_axis[1].portable_atan2(x_axis[0]);
                    out.push(PlanarSegment::Arc {
                        center: Point2::from(*center),
                        radius,
                        start_angle: base + turn * start,
                        end_angle: base + turn * end,
                    });
                }
            }
            Self::Ellipse { start, end, .. } => {
                let steps = cadmpeg_core::convert::truncate_f64_to_u32(
                    ((end - start).abs() / POLY_STEP_RAD).ceil(),
                )
                .unwrap_or(1024)
                .clamp(4, 1024);
                let mut sag = 0.0_f64;
                for k in 0..steps {
                    let at = |step: f64| step / f64::from(steps);
                    let step = f64::from(k);
                    let side = chord(at(step), at(step + 1.0));
                    sag = sag.max(side.distance(Point2::from(self.point_at(at(step + 0.5)))));
                    out.push(side);
                }
                return sag;
            }
        }
        0.0
    }

    /// Samples this curve into a polyline (omitting the final endpoint).
    pub(crate) fn sample_polyline(&self, out: &mut Vec<Vec2>) {
        match self {
            Self::Line { from, .. } => out.push(*from),
            Self::Arc { start, end, .. } | Self::Ellipse { start, end, .. } => {
                let raw_steps = cadmpeg_core::convert::truncate_f64_to_u32(
                    ((end - start).abs() / POLY_STEP_RAD).ceil(),
                )
                .unwrap_or(1024);
                let steps = raw_steps.clamp(4, 1024);
                for k in 0..steps {
                    out.push(self.point_at(f64::from(k) / f64::from(steps)));
                }
            }
        }
    }
}

/// One curve entry paired with its Revit record metadata.
#[derive(Debug, Clone)]
pub(crate) struct SketchCurveRecord {
    pub(crate) id: u64,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) plane_id: Option<u64>,
    pub(crate) curve: Curve3,
    pub(crate) is_axis: bool,
    pub(crate) is_old_axis: bool,
    pub(crate) is_reference_line: bool,
}

/// One closed loop of indexed sketch curves.
#[derive(Debug, Clone)]
pub(crate) struct ClosedLoop {
    /// `(curve_index_in_input, reversed)` pairs in loop order.
    pub(crate) members: Vec<(usize, bool)>,
    pub(crate) curves: Vec<Curve2>,
    pub(crate) signed_area: f64,
    pub(crate) depth: usize,
}

/// One parsed `VarSketch` record.
#[derive(Debug, Clone)]
pub(crate) struct VarSketchRecord {
    pub(crate) plane_id: Option<u64>,
    pub(crate) is_host_for_reference_lines: bool,
}

/// One parsed `Path3d` record.
#[derive(Debug, Clone)]
pub(crate) struct Path3dRecord {
    pub(crate) id: u64,
    pub(crate) curves: Vec<Curve3>,
}

/// One parsed family dimension (`LinearDimString`, `RadialDim`, `AngularDim`).
#[derive(Debug, Clone)]
pub(crate) struct FamilyDimRecord {
    pub(crate) id: u64,
    pub(crate) kind: FamilyDimKind,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) segments: Vec<FamilyDimSegment>,
    pub(crate) use_equality_formula: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FamilyDimKind {
    Linear,
    Radial,
    Angular,
}

/// One segment of a dimension string, carrying any parameter label.
#[derive(Debug, Clone)]
pub(crate) struct FamilyDimSegment {
    pub(crate) label_param_id: Option<i64>,
}

/// One parsed `Alignment` constraint record.
#[derive(Debug, Clone)]
pub(crate) struct AlignmentRecord {
    pub(crate) id: u64,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) is_locked: bool,
}

/// Parses a `SketchPlane` record into its orthonormal frame.
pub(super) fn parse_sketch_plane(graph: &ObjectGraph) -> Option<SketchPlaneRecord> {
    let root = graph.root()?;
    let flip_z = root.fields.bool_field("m_flipZ").unwrap_or(false);
    let trf = graph.objects_of_class("Trf").next()?.1;
    let rows_val = trf.fields.array_field("m_3x3")?;
    if rows_val.len() != 3 {
        return None;
    }
    let mut m = [[0.0_f64; 3]; 3];
    for (dst, r) in m.iter_mut().zip(rows_val.iter()) {
        *dst = r.as_point3_ft()?;
    }
    let origin = trf.field("m_or")?.as_point3_ft()?;
    let x_axis = [m[0][0], m[1][0], m[2][0]];
    let y_axis = [m[0][1], m[1][1], m[2][1]];
    let raw_z = [m[0][2], m[1][2], m[2][2]];
    if !is_orthonormal(x_axis, y_axis, raw_z) {
        return None;
    }
    let z_axis = if flip_z {
        [-raw_z[0], -raw_z[1], -raw_z[2]]
    } else {
        raw_z
    };
    Some(SketchPlaneRecord {
        frame: PlaneFrame {
            origin,
            x_axis,
            y_axis,
            z_axis,
            raw_z,
            flip_z,
        },
    })
}

/// Parses a `ProfileRefPlane` record.
pub(super) fn parse_profile_ref_plane(graph: &ObjectGraph) -> Option<ProfileRefPlaneRecord> {
    let root = graph.root()?;
    let attachment_point = root.field("m_attachmentPoint")?.as_point3_ft()?;
    let plane = graph.objects_of_class("Plane").next()?.1;
    plane.field("m_origin")?;
    let x_axis = plane.field("m_xVec")?.as_point3_ft()?;
    let y_axis = plane.field("m_yVec")?.as_point3_ft()?;
    Some(ProfileRefPlaneRecord {
        attachment_point,
        x_axis,
        y_axis,
    })
}

/// Parses a `RefPlane` datum record.
pub(super) fn parse_ref_plane(id: u64, graph: &ObjectGraph) -> Option<RefPlaneRecord> {
    let root = graph.root()?;
    let free_end = root.field("m_freeEnd")?.as_point3_ft()?;
    let bubble_end = root.field("m_bubbleEnd")?.as_point3_ft()?;
    let cut_vec = root
        .field("m_cutVec")
        .and_then(FieldValue::as_point3_ft)
        .unwrap_or([0.0, 0.0, 1.0]);
    Some(RefPlaneRecord {
        id,
        name: root
            .fields
            .str_field("m_text")
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        free_end,
        bubble_end,
        cut_vec,
        ref_name_code: root.fields.i64_field("m_refName"),
        defines_origin: root.fields.bool_field("m_definesOrigin").unwrap_or(false),
        defines_wall_closure: root
            .fields
            .bool_field("m_definesWallClosure")
            .unwrap_or(false),
    })
}

/// Parses a `VarSketch` record.
pub(super) fn parse_var_sketch(graph: &ObjectGraph) -> Option<VarSketchRecord> {
    let root = graph.root()?;
    let plane_id = root
        .fields
        .elem_id("m_sketchPlaneId")
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    let mut member_curve_ids = Vec::new();
    if let Some((_idx, pair_set)) = graph.follow_field(0, "m_elemIdsPairSet") {
        if let Some(arr) = pair_set.fields.array_field("m_data") {
            for item in arr {
                if let Some(cid) = item
                    .get("m_elementId")
                    .and_then(FieldValue::as_elem_id)
                    .and_then(|v| u64::try_from(v).ok())
                    .filter(|&v| v > 0)
                {
                    member_curve_ids.push(cid);
                }
            }
        }
    }
    Some(VarSketchRecord {
        plane_id,
        is_host_for_reference_lines: root
            .fields
            .bool_field("m_isHostForReferenceLines")
            .unwrap_or(false),
    })
}

/// Parses a `CurveElem` record, following `CurveElemDriver.m_pCrv` so
/// auxiliary center marks are skipped.
pub(super) fn parse_curve_elem(id: u64, graph: &ObjectGraph) -> Option<SketchCurveRecord> {
    let root = graph.root()?;
    let sketch_id = graph
        .objects_of_class("SketchMembership")
        .next()
        .and_then(|(_, o)| o.fields.elem_id("m_groupId"))
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    let plane_id = root
        .fields
        .elem_id("m_sketchPlaneId")
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    let (drv_idx, _drv_obj) = graph.objects_of_class("CurveElemDriver").next()?;
    let (_, crv_obj) = graph.follow_field(drv_idx, "m_pCrv")?;
    let curve = parse_gcurve(crv_obj)?;
    let is_reference_line = root.fields.bool_field("m_isReferenceLine").unwrap_or(false);

    let (is_axis, is_old_axis) =
        graph
            .objects_of_class("RevolutionCurveData")
            .next()
            .map_or((false, false), |(_, rcd)| {
                (
                    rcd.fields.bool_field("m_axis").unwrap_or(false),
                    rcd.fields.bool_field("m_bOldAxis").unwrap_or(false),
                )
            });

    Some(SketchCurveRecord {
        id,
        sketch_id,
        plane_id,
        curve,
        is_axis,
        is_old_axis,
        is_reference_line,
    })
}

/// Extracts curves stored inside `CurveLoop` pointers on `root_field`.
pub(super) fn parse_curve_loops_field(graph: &ObjectGraph, root_field: &str) -> Vec<Curve3> {
    let Some(root) = graph.root() else {
        return Vec::new();
    };
    let Some(loop_ptrs) = root.fields.array_field(root_field) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ptr_val in loop_ptrs {
        let Some(loop_idx) = ptr_val.as_ptr().and_then(|p| graph.follow(0, p)) else {
            continue;
        };
        let Some(loop_obj) = graph.objects.get(loop_idx) else {
            continue;
        };
        let Some(curve_ptrs) = loop_obj.fields.array_field("m_curves") else {
            continue;
        };
        for cptr in curve_ptrs {
            if let Some(cidx) = cptr.as_ptr().and_then(|p| graph.follow(loop_idx, p)) {
                if let Some(cobj) = graph.objects.get(cidx) {
                    if let Some(cv) = parse_gcurve(cobj) {
                        out.push(cv);
                    }
                }
            }
        }
    }
    out
}

/// Parses a `GLine`, `GArc`, `GEllipse`, `GNurbSpline`, or `GHermiteSpline`.
pub(super) fn parse_gcurve(obj: &GraphObject) -> Option<Curve3> {
    match obj.class_name.as_ref() {
        "GLine" => {
            let origin = obj.field("m_origin")?.as_point3_ft()?;
            let dir = obj.field("m_dirVec")?.as_point3_ft()?;
            let rng = pair_f64(obj.field("m_endParams")?)?;
            Some(Curve3::Line {
                from: [
                    origin[0] + dir[0] * rng[0],
                    origin[1] + dir[1] * rng[0],
                    origin[2] + dir[2] * rng[0],
                ],
                to: [
                    origin[0] + dir[0] * rng[1],
                    origin[1] + dir[1] * rng[1],
                    origin[2] + dir[2] * rng[1],
                ],
            })
        }
        "GArc" => {
            let center = obj.field("m_center")?.as_point3_ft()?;
            let x_axis = obj.field("m_xVec")?.as_point3_ft()?;
            let y_axis = obj.field("m_yVec")?.as_point3_ft()?;
            let radius = obj.fields.f64_field("m_radius")?;
            if !radius.is_finite() || radius <= 0.0 || !is_unit_pair(x_axis, y_axis) {
                return None;
            }
            let rng = pair_f64(obj.field("m_endParams")?)?;
            let is_full_circle = (rng[1] - rng[0]).abs() < PARAM_ANGLE_TOL_RAD;
            let (start, end) = if is_full_circle {
                (rng[0], rng[0] + TAU)
            } else {
                (rng[0], rng[1])
            };
            if !valid_param_range(start, end) {
                return None;
            }
            Some(Curve3::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start,
                end,
                is_full_circle,
            })
        }
        "GEllipse" => {
            let center = obj.field("m_center")?.as_point3_ft()?;
            let x_axis = obj.field("m_xVec")?.as_point3_ft()?;
            let y_axis = obj.field("m_yVec")?.as_point3_ft()?;
            let x_len = obj.fields.f64_field("m_xLen")?;
            let y_len = obj.fields.f64_field("m_yLen")?;
            if !x_len.is_finite()
                || x_len <= 0.0
                || !y_len.is_finite()
                || y_len <= 0.0
                || !is_unit_pair(x_axis, y_axis)
            {
                return None;
            }
            let rng = pair_f64(obj.field("m_endParams")?)?;
            let is_full_ellipse = (rng[1] - rng[0]).abs() < PARAM_ANGLE_TOL_RAD;
            let (start, end) = if is_full_ellipse {
                (rng[0], rng[0] + TAU)
            } else {
                (rng[0], rng[1])
            };
            if !valid_param_range(start, end) {
                return None;
            }
            Some(Curve3::Ellipse {
                center,
                x_axis,
                y_axis,
                x_len,
                y_len,
                start,
                end,
                is_full_ellipse,
            })
        }
        "GNurbSpline" => {
            let degree = u32::try_from(obj.fields.i64_field("m_Degree").unwrap_or(3)).ok()?;
            let closed = obj.fields.bool_field("m_Closed").unwrap_or(false);
            let rational = obj.fields.bool_field("m_Rational").unwrap_or(false);
            let mut control_points = Vec::new();
            if let Some(arr) = obj.fields.array_field("m_ctrlPoints") {
                for cp in arr {
                    let pt = cp.get("m_Point")?.as_point3_ft()?;
                    let w = cp.get("m_w").and_then(FieldValue::as_f64).unwrap_or(1.0);
                    control_points.push((pt, w));
                }
            }
            let knots = obj
                .fields
                .array_field("m_Knots")
                .map(|arr| arr.iter().filter_map(FieldValue::as_f64).collect())
                .unwrap_or_default();
            Some(Curve3::NurbsSpline {
                degree,
                closed,
                rational,
                control_points,
                knots,
            })
        }
        "GHermiteSpline" => {
            let mut points = Vec::new();
            let mut tangents = Vec::new();
            let mut params = Vec::new();
            if let Some(arr) = obj.fields.array_field("m_NodeArray") {
                for node in arr {
                    let pt = node.get("m_iPoint")?.as_point3_ft()?;
                    let tan = node
                        .get("m_iTangent")
                        .and_then(FieldValue::as_point3_ft)
                        .unwrap_or([0.0, 0.0, 0.0]);
                    let param = node
                        .get("m_iParametr")
                        .and_then(FieldValue::as_f64)
                        .unwrap_or(0.0);
                    points.push(pt);
                    tangents.push(tan);
                    params.push(param);
                }
            }
            Some(Curve3::HermiteSpline {
                points,
                tangents,
                params,
            })
        }
        _ => None,
    }
}

/// Parses a `Path3d` record.
pub(super) fn parse_path3d(id: u64, graph: &ObjectGraph) -> Path3dRecord {
    Path3dRecord {
        id,
        curves: parse_curve_loops_field(graph, "m_curveLoops"),
    }
}

/// Parses a `LinearDimString`, `RadialDim`, or `AngularDim` record.
pub(super) fn parse_family_dim(
    id: u64,
    kind: FamilyDimKind,
    graph: &ObjectGraph,
) -> Option<FamilyDimRecord> {
    let root = graph.root()?;
    let sketch_id = graph
        .objects_of_class("SketchMembership")
        .next()
        .and_then(|(_, o)| o.fields.elem_id("m_groupId"))
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    let mut ref_elem_ids = Vec::new();
    let mut seen_refs = BTreeSet::new();
    for o in &graph.objects {
        if let Some(eid) = o
            .field("m_geomRef")
            .and_then(|gr| gr.get("m_elemId"))
            .and_then(FieldValue::as_elem_id)
        {
            if eid > 0 && seen_refs.insert(eid) {
                ref_elem_ids.push(eid);
            }
        }
    }
    let mut segments = Vec::new();
    if let Some(arr) = root.fields.array_field("m_ArrSegInfo") {
        for seg in arr {
            let label_param_id = seg
                .get("m_paramId")
                .and_then(FieldValue::as_elem_id)
                .filter(|&v| v != -1);
            segments.push(FamilyDimSegment { label_param_id });
        }
    }
    Some(FamilyDimRecord {
        id,
        kind,
        sketch_id,
        segments,
        use_equality_formula: root
            .fields
            .bool_field("m_useEqualityFormula")
            .unwrap_or(false),
    })
}

/// Parses an `Alignment` record.
pub(super) fn parse_alignment(id: u64, graph: &ObjectGraph) -> Option<AlignmentRecord> {
    let root = graph.root()?;
    let sketch_id = graph
        .objects_of_class("SketchMembership")
        .next()
        .and_then(|(_, o)| o.fields.elem_id("m_groupId"))
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    let mut ref_elem_ids = Vec::new();
    let mut seen_refs = BTreeSet::new();
    for o in &graph.objects {
        if let Some(eid) = o
            .field("m_geomRef")
            .and_then(|gr| gr.get("m_elemId"))
            .and_then(FieldValue::as_elem_id)
        {
            if eid > 0 && seen_refs.insert(eid) {
                ref_elem_ids.push(eid);
            }
        }
    }
    Some(AlignmentRecord {
        id,
        sketch_id,
        is_locked: root.fields.bool_field("m_locked").unwrap_or(false),
    })
}

/// Chains planar curves into closed loops and classifies nesting depths.
pub(super) fn assemble_profile_loops(curves: &[Curve2]) -> Result<Vec<ClosedLoop>, String> {
    if curves.is_empty() {
        return Err("sketch contains no curves".to_owned());
    }
    if curves.len() > MAX_SKETCH_CURVES {
        return Err("sketch curve count exceeds chaining limit".to_owned());
    }
    let ends = curves
        .iter()
        .flat_map(|curve| [curve.start_point(), curve.end_point()])
        .collect::<Vec<_>>();
    let joint = |end: usize| {
        ends[..end]
            .iter()
            .position(|other| dist2(*other, ends[end]) <= JOIN_TOLERANCE_FT)
            .unwrap_or(end)
    };
    let joints = (0..curves.len())
        .map(|curve| [joint(2 * curve), joint(2 * curve + 1)])
        .collect::<Vec<_>>();
    let found = chains::loops(&joints);
    if !found.branched.is_empty() {
        return Err("sketch loop is branching".to_owned());
    }
    // A spur on a loop is left out. Loose curves that touch no loop are an
    // outline that does not close.
    let mut reached = found
        .closed
        .iter()
        .flatten()
        .flat_map(|link| joints[link.curve])
        .collect::<HashSet<_>>();
    let mut loose = found.loose;
    loop {
        let count = loose.len();
        loose.retain(|&curve| {
            let touches = joints[curve].iter().any(|joint| reached.contains(joint));
            if touches {
                reached.extend(joints[curve]);
            }
            !touches
        });
        if loose.len() == count {
            break;
        }
    }
    if found.closed.is_empty() || !loose.is_empty() {
        return Err("sketch loop failed to close".to_owned());
    }
    let mut loops = Vec::new();

    for links in found.closed {
        let members = links
            .iter()
            .map(|link| (link.curve, link.reversed))
            .collect::<Vec<_>>();
        let chain = members
            .iter()
            .map(|&(curve, reversed)| {
                if reversed {
                    curves[curve].reversed()
                } else {
                    curves[curve].clone()
                }
            })
            .collect::<Vec<_>>();

        let signed_area = chain.iter().map(Curve2::signed_area_term).sum();
        loops.push(ClosedLoop {
            members,
            curves: chain,
            signed_area,
            depth: 0,
        });
    }

    let sides: Vec<(Vec<PlanarSegment>, f64)> = loops
        .iter()
        .map(|lp| {
            let mut sides = Vec::new();
            let contact = lp
                .curves
                .iter()
                .map(|curve| curve.push_sides(&mut sides))
                .fold(JOIN_TOLERANCE_FT, f64::max);
            (sides, contact)
        })
        .collect();
    for (at, (first, contact)) in sides.iter().enumerate() {
        if loop_crosses_itself(first, *contact)
            || sides
                .iter()
                .skip(at + 1)
                .any(|(second, other)| loops_cross(first, second, contact.max(*other)))
        {
            return Err("sketch loops cross".to_owned());
        }
    }

    // Compute loop nesting depths via point-in-polygon on sampled outlines.
    let polys: Vec<Vec<Vec2>> = loops
        .iter()
        .map(|lp| {
            let mut pts = Vec::new();
            for c in &lp.curves {
                c.sample_polyline(&mut pts);
            }
            pts
        })
        .collect();
    let nesting = Nesting::new(loops.len(), |outer, inner| {
        loops[outer].signed_area.abs() > loops[inner].signed_area.abs()
            && polys[inner]
                .first()
                .is_some_and(|&probe| encloses(polys[outer].iter().copied(), probe))
    });
    for (at, lp) in loops.iter_mut().enumerate() {
        lp.depth = nesting.around(at).len();
    }

    Ok(loops)
}

fn pair_f64(val: &FieldValue) -> Option<[f64; 2]> {
    let arr = val.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let a = arr[0].as_f64()?;
    let b = arr[1].as_f64()?;
    (a.is_finite() && b.is_finite()).then_some([a, b])
}

fn valid_param_range(start: f64, end: f64) -> bool {
    start.is_finite()
        && end.is_finite()
        && start.abs() <= MAX_PARAM_ANGLE
        && end.abs() <= MAX_PARAM_ANGLE
        && (end - start).abs() <= TAU + PARAM_ANGLE_TOL_RAD
}

fn is_unit_pair(x: Vec3, y: Vec3) -> bool {
    (dot3(x, x) - 1.0).abs() <= FRAME_TOLERANCE
        && (dot3(y, y) - 1.0).abs() <= FRAME_TOLERANCE
        && dot3(x, y).abs() <= FRAME_TOLERANCE
}

fn is_orthonormal(x: Vec3, y: Vec3, z: Vec3) -> bool {
    cadmpeg_ir::transform::Transform::from_columns([
        cadmpeg_ir::math::Vector3::new(x[0], x[1], x[2]),
        cadmpeg_ir::math::Vector3::new(y[0], y[1], y[2]),
        cadmpeg_ir::math::Vector3::new(z[0], z[1], z[2]),
    ])
    .is_some_and(|frame| frame.rigid_deviation() <= FRAME_TOLERANCE)
}

#[inline]
pub(super) fn dot3(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub(super) fn sub3(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub(super) fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub(super) fn norm3(a: Vec3) -> f64 {
    libm::sqrt(dot3(a, a))
}

#[inline]
pub(super) fn dist2(a: Vec2, b: Vec2) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}
