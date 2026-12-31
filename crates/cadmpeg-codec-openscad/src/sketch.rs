// SPDX-License-Identifier: Apache-2.0
//! Exact 2D sketch profile lowering for `OpenSCAD` `linear_extrude` and
//! `rotate_extrude`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, Sketch, SketchEntity, SketchLoop, SketchOrigin,
    SketchPlane, SketchSolve, SolveState,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, PositiveLength, UnitVector2, UnitVector3};

use crate::eval::{Mat2D, Mat4};

/// Maximum loops permitted in a single lowered 2D sketch.
// resource-cap: MAX_SKETCH_LOOPS = 2
pub(crate) const MAX_SKETCH_LOOPS: usize = 4_096;

/// Maximum curve entities permitted in a single lowered 2D sketch.
// resource-cap: MAX_SKETCH_ENTITIES = 2
pub(crate) const MAX_SKETCH_ENTITIES: usize = 50_000;

/// Default segment count used when discretizing curved 2D loops for boolean,
/// offset, hull, or tessellated extrusion operations.
pub(crate) const DEFAULT_CURVE_SEGMENTS: usize = 32;

/// Geometric tolerance for duplicate vertices and degenerate areas.
pub(crate) const GEOM_TOL: f64 = 1e-12;

/// Tolerance for checking that a `rotate_extrude` profile stays in `x >= 0`.
pub(crate) const AXIS_TOL: f64 = 1e-9;

/// Relative tolerance for treating an ellipse's semi-axes as a circle.
const ELLIPSE_ISO_TOL: f64 = 1e-6;

/// Closed 2D contour in sketch coordinates.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Loop2D {
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Ellipse {
        center: [f64; 2],
        /// Unit vector along the major semi-axis.
        major: [f64; 2],
        /// `[major_radius, minor_radius]` with `major_radius >= minor_radius > 0`.
        radii: [f64; 2],
    },
    Polygon {
        vertices: Vec<[f64; 2]>,
    },
}

impl Loop2D {
    pub(crate) fn bbox(&self) -> [f64; 4] {
        match self {
            Self::Circle { center, radius } => [
                center[0] - radius,
                center[1] - radius,
                center[0] + radius,
                center[1] + radius,
            ],
            Self::Ellipse {
                center,
                major,
                radii: [a, b],
            } => {
                // Exact axis-aligned extent of a rotated ellipse.
                let ux = major[0];
                let uy = major[1];
                let rx = (a * a * ux * ux + b * b * uy * uy).sqrt();
                let ry = (a * a * uy * uy + b * b * ux * ux).sqrt();
                [
                    center[0] - rx,
                    center[1] - ry,
                    center[0] + rx,
                    center[1] + ry,
                ]
            }
            Self::Polygon { vertices } => {
                let mut min_x = vertices[0][0];
                let mut min_y = vertices[0][1];
                let mut max_x = min_x;
                let mut max_y = min_y;
                for v in &vertices[1..] {
                    min_x = min_x.min(v[0]);
                    min_y = min_y.min(v[1]);
                    max_x = max_x.max(v[0]);
                    max_y = max_y.max(v[1]);
                }
                [min_x, min_y, max_x, max_y]
            }
        }
    }

    pub(crate) fn abs_area(&self) -> f64 {
        match self {
            Self::Circle { radius, .. } => std::f64::consts::PI * radius * radius,
            Self::Ellipse { radii: [a, b], .. } => std::f64::consts::PI * a * b,
            Self::Polygon { vertices } => signed_area(vertices).abs(),
        }
    }

    pub(crate) fn sample_point(&self) -> [f64; 2] {
        match self {
            Self::Circle { center, radius } => [center[0] + radius, center[1]],
            Self::Ellipse {
                center,
                major,
                radii: [a, _],
            } => [center[0] + a * major[0], center[1] + a * major[1]],
            Self::Polygon { vertices } => vertices[0],
        }
    }

    pub(crate) fn contains_point(&self, p: [f64; 2]) -> bool {
        match self {
            Self::Circle { center, radius } => {
                let dx = p[0] - center[0];
                let dy = p[1] - center[1];
                dx * dx + dy * dy < radius * radius
            }
            Self::Ellipse {
                center,
                major,
                radii: [r_maj, r_min],
            } => {
                let dx = p[0] - center[0];
                let dy = p[1] - center[1];
                let local_u = dx * major[0] + dy * major[1];
                let local_v = -dx * major[1] + dy * major[0];
                (local_u * local_u) / (r_maj * r_maj) + (local_v * local_v) / (r_min * r_min) < 1.0
            }
            Self::Polygon { vertices } => point_in_polygon(p, vertices),
        }
    }

    pub(crate) fn contains_point_strict(&self, p: [f64; 2], tol: f64) -> bool {
        match self {
            Self::Circle { center, radius } => {
                let dx = p[0] - center[0];
                let dy = p[1] - center[1];
                let d = (dx * dx + dy * dy).sqrt();
                d + tol < *radius
            }
            Self::Ellipse {
                center,
                major,
                radii: [r_maj, r_min],
            } => {
                let dx = p[0] - center[0];
                let dy = p[1] - center[1];
                let local_u = dx * major[0] + dy * major[1];
                let local_v = -dx * major[1] + dy * major[0];
                let norm = ((local_u * local_u) / (r_maj * r_maj)
                    + (local_v * local_v) / (r_min * r_min))
                    .sqrt();
                let r_eff = (*r_maj).min(*r_min);
                norm * r_eff + tol < r_eff
            }
            Self::Polygon { vertices } => {
                if !point_in_polygon(p, vertices) {
                    return false;
                }
                for i in 0..vertices.len() {
                    let Some(ni) = next_wrap(i, vertices.len()) else {
                        return false;
                    };
                    if point_segment_dist_sq(p, vertices[i], vertices[ni]) <= tol * tol {
                        return false;
                    }
                }
                true
            }
        }
    }

    pub(crate) fn ensure_ccw(&mut self) {
        if let Self::Polygon { vertices } = self {
            if signed_area(vertices) < 0.0 {
                vertices.reverse();
            }
        }
    }

    pub(crate) fn ensure_cw(&mut self) {
        if let Self::Polygon { vertices } = self {
            if signed_area(vertices) > 0.0 {
                vertices.reverse();
            }
        }
    }

    /// Samples this loop as a closed CCW vertex ring with at least 3 vertices.
    pub(crate) fn to_ccw_vertices(&self, segments: usize) -> Option<Vec<[f64; 2]>> {
        let segs = segments.clamp(8, MAX_SKETCH_ENTITIES);
        let mut verts = match self {
            Self::Polygon { vertices } => {
                let mut v = vertices.clone();
                if signed_area(&v) < 0.0 {
                    v.reverse();
                }
                v
            }
            Self::Circle { center, radius } => {
                let mut v = Vec::with_capacity(segs);
                let step = std::f64::consts::TAU / f64::from(u32::try_from(segs).ok()?);
                for k in 0..segs {
                    let ang = step * f64::from(u32::try_from(k).ok()?);
                    let (s, c) = ang.sin_cos();
                    v.push([center[0] + radius * c, center[1] + radius * s]);
                }
                v
            }
            Self::Ellipse {
                center,
                major,
                radii: [r_maj, r_min],
            } => {
                let minor = [-major[1], major[0]];
                let mut ring = Vec::with_capacity(segs);
                let step = std::f64::consts::TAU / f64::from(u32::try_from(segs).ok()?);
                for k in 0..segs {
                    let ang = step * f64::from(u32::try_from(k).ok()?);
                    let (sin_a, cos_a) = ang.sin_cos();
                    ring.push([
                        center[0] + r_maj * cos_a * major[0] + r_min * sin_a * minor[0],
                        center[1] + r_maj * cos_a * major[1] + r_min * sin_a * minor[1],
                    ]);
                }
                ring
            }
        };
        if verts.len() < 3 {
            return None;
        }
        if signed_area(&verts) < 0.0 {
            verts.reverse();
        }
        Some(verts)
    }

    /// Samples this loop as a closed vertex ring preserving its orientation
    /// (outer loops CCW, holes CW).
    pub(crate) fn to_oriented_vertices(&self, segments: usize, ccw: bool) -> Option<Vec<[f64; 2]>> {
        let mut verts = self.to_ccw_vertices(segments)?;
        if !ccw {
            verts.reverse();
        }
        Some(verts)
    }
}

/// One closed 2D region: a CCW outer loop and zero or more CW hole loops.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Region2D {
    pub(crate) outer: Loop2D,
    pub(crate) holes: Vec<Loop2D>,
}

/// Lowers `square(size, center)` transformed by `xform` into a CCW [`Region2D`].
pub(crate) fn square_region(size: [f64; 2], center: bool, xform: &Mat2D) -> Option<Region2D> {
    let (w, h) = (size[0], size[1]);
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let raw = if center {
        [
            [-w * 0.5, -h * 0.5],
            [w * 0.5, -h * 0.5],
            [w * 0.5, h * 0.5],
            [-w * 0.5, h * 0.5],
        ]
    } else {
        [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
    };
    let mut vertices = Vec::with_capacity(4);
    for pt in raw {
        vertices.push(xform.apply(pt)?);
    }
    let mut outer = Loop2D::Polygon { vertices };
    outer.ensure_ccw();
    if outer.abs_area() <= GEOM_TOL {
        return None;
    }
    Some(Region2D {
        outer,
        holes: Vec::new(),
    })
}

/// Lowers `circle(r)` transformed by `xform` into an exact [`Region2D`]: a
/// [`Loop2D::Circle`] for isotropic orthogonal transforms, or a
/// [`Loop2D::Ellipse`] via closed-form 2×2 eigen-decomposition of `A * A^T`
/// for anisotropic scaling or shear. Returns `None` if `xform` is singular.
pub(crate) fn circle_region(radius: f64, xform: &Mat2D) -> Option<Region2D> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let det = xform.det();
    if !det.is_finite() || det.abs() <= GEOM_TOL {
        return None;
    }
    let center = xform.apply([0.0, 0.0])?;
    if let Some(scale) = xform.isotropic_scale() {
        let scaled_r = radius * scale;
        if !scaled_r.is_finite() || scaled_r <= 0.0 {
            return None;
        }
        return Some(Region2D {
            outer: Loop2D::Circle {
                center,
                radius: scaled_r,
            },
            holes: Vec::new(),
        });
    }
    // Symmetric positive-definite matrix M = A * A^T gives squared semi-axes
    // and principal axis directions of the linear image of the unit circle.
    let m00 = xform.a * xform.a + xform.b * xform.b;
    let m01 = xform.a * xform.c + xform.b * xform.d;
    let m11 = xform.c * xform.c + xform.d * xform.d;
    let tr = m00 + m11;
    let diff = m00 - m11;
    let disc = (diff * diff + 4.0 * m01 * m01).sqrt();
    let lam1 = (tr + disc) * 0.5;
    let lam2 = (tr - disc) * 0.5;
    if !lam1.is_finite() || !lam2.is_finite() || lam1 <= 0.0 || lam2 <= 0.0 {
        return None;
    }
    let r_maj = radius * lam1.sqrt();
    let r_min = radius * lam2.sqrt();
    if !r_maj.is_finite() || !r_min.is_finite() || r_maj <= 0.0 || r_min <= 0.0 {
        return None;
    }
    let (r_maj, r_min) = if r_maj >= r_min {
        (r_maj, r_min)
    } else {
        (r_min, r_maj)
    };
    if (r_maj - r_min) <= ELLIPSE_ISO_TOL * r_maj {
        return Some(Region2D {
            outer: Loop2D::Circle {
                center,
                radius: (r_maj + r_min) * 0.5,
            },
            holes: Vec::new(),
        });
    }
    let angle = 0.5 * (2.0 * m01).atan2(diff);
    let (sy, cx) = angle.sin_cos();
    let len = cx.hypot(sy);
    if !len.is_finite() || len <= GEOM_TOL {
        return None;
    }
    Some(Region2D {
        outer: Loop2D::Ellipse {
            center,
            major: [cx / len, sy / len],
            radii: [r_maj, r_min],
        },
        holes: Vec::new(),
    })
}

/// Lowers `polygon(points, paths)` transformed by `xform` into one or more
/// [`Region2D`]s with CCW outer loops and CW hole loops classified by even-odd
/// containment nesting.
pub(crate) fn polygon_regions(
    points: &[[f64; 2]],
    paths: Option<&[Vec<usize>]>,
    xform: &Mat2D,
) -> Option<Vec<Region2D>> {
    if points.len() < 3 {
        return None;
    }
    let mut raw_loops: Vec<Loop2D> = Vec::new();
    match paths {
        None => {
            let vertices = clean_transformed_loop(points, xform)?;
            raw_loops.push(Loop2D::Polygon { vertices });
        }
        Some(path_list) => {
            if path_list.is_empty() || path_list.len() > MAX_SKETCH_LOOPS {
                return None;
            }
            for path in path_list {
                let mut loop_pts = Vec::with_capacity(path.len());
                for &idx in path {
                    loop_pts.push(*points.get(idx)?);
                }
                let vertices = clean_transformed_loop(&loop_pts, xform)?;
                raw_loops.push(Loop2D::Polygon { vertices });
            }
        }
    }

    if raw_loops.len() == 1 {
        let mut outer = raw_loops.into_iter().next()?;
        outer.ensure_ccw();
        return Some(vec![Region2D {
            outer,
            holes: Vec::new(),
        }]);
    }

    // Reject crossing edges between distinct loops.
    for i in 0..raw_loops.len() {
        for j in i.checked_add(1)?..raw_loops.len() {
            if loops_cross(&raw_loops[i], &raw_loops[j]) {
                return None;
            }
        }
    }

    // Determine nesting depth and immediate parent loop (smallest enclosing loop).
    let areas: Vec<f64> = raw_loops.iter().map(Loop2D::abs_area).collect();
    let mut depths = vec![0usize; raw_loops.len()];
    let mut parents: Vec<Option<usize>> = vec![None; raw_loops.len()];

    for (i, inner) in raw_loops.iter().enumerate() {
        let probe = inner.sample_point();
        let mut best_parent: Option<(usize, f64)> = None;
        for (j, outer) in raw_loops.iter().enumerate() {
            if i == j {
                continue;
            }
            if areas[j] > areas[i] && outer.contains_point(probe) {
                depths[i] = depths[i].checked_add(1)?;
                if best_parent.is_none_or(|(_, best_area)| areas[j] < best_area) {
                    best_parent = Some((j, areas[j]));
                }
            }
        }
        parents[i] = best_parent.map(|(idx, _)| idx);
    }

    let mut region_index_for_loop: Vec<Option<usize>> = vec![None; raw_loops.len()];
    let mut regions: Vec<Region2D> = Vec::new();
    for (i, lp) in raw_loops.iter().enumerate() {
        if depths[i] & 1 == 0 {
            let mut outer = lp.clone();
            outer.ensure_ccw();
            region_index_for_loop[i] = Some(regions.len());
            regions.push(Region2D {
                outer,
                holes: Vec::new(),
            });
        }
    }
    for (i, lp) in raw_loops.iter().enumerate() {
        if depths[i] & 1 == 1 {
            let parent_idx = parents[i]?;
            let reg_idx = region_index_for_loop[parent_idx]?;
            let mut hole = lp.clone();
            hole.ensure_cw();
            regions[reg_idx].holes.push(hole);
        }
    }

    if regions.is_empty() {
        None
    } else {
        Some(regions)
    }
}

/// Checks that all sibling regions are strictly disjoint (no shared boundary
/// crossing and no containment overlap).
pub(crate) fn regions_are_disjoint(regions: &[Region2D]) -> bool {
    for i in 0..regions.len() {
        let Some(next) = i.checked_add(1) else {
            return false;
        };
        for j in next..regions.len() {
            if !loops_disjoint(&regions[i].outer, &regions[j].outer) {
                return false;
            }
        }
    }
    true
}

/// Checks that every region lies on the `x >= 0` half-plane with positive extent
/// (required for exact `rotate_extrude` around `+Z`).
pub(crate) fn regions_are_positive_x(regions: &[Region2D]) -> bool {
    if regions.is_empty() {
        return false;
    }
    let mut max_x = f64::NEG_INFINITY;
    for region in regions {
        for lp in std::iter::once(&region.outer).chain(region.holes.iter()) {
            match lp {
                Loop2D::Circle { center, radius } => {
                    if center[0] - radius < -AXIS_TOL {
                        return false;
                    }
                    max_x = max_x.max(center[0] + radius);
                }
                Loop2D::Ellipse { .. } => {
                    let bb = lp.bbox();
                    if bb[0] < -AXIS_TOL {
                        return false;
                    }
                    max_x = max_x.max(bb[2]);
                }
                Loop2D::Polygon { vertices } => {
                    for v in vertices {
                        if v[0] < -AXIS_TOL {
                            return false;
                        }
                        max_x = max_x.max(v[0]);
                    }
                }
            }
        }
    }
    max_x > AXIS_TOL
}

/// Returns the sketch plane construction for `rotate_extrude` (the local XZ
/// plane mapped as `(x, y) -> (x, 0, y)` with right-handed normal `-Y`),
/// transformed by the outer rigid 3D frame.
pub(crate) fn make_revolve_plane_frame(outer_xform: &Mat4) -> Option<Construction<kinds::Frame>> {
    let xz_basis = Mat4::from_rows([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])?;
    outer_xform.mul(&xz_basis)?.rigid_frame()
}

/// Returns the revolve axis construction (`+Z` transformed by the outer rigid
/// 3D frame).
pub(crate) fn make_revolve_axis(outer_xform: &Mat4) -> Option<Construction<kinds::Axis>> {
    let frame = outer_xform.rigid_frame()?.resolved?;
    Some(Construction::new(
        Vec::new(),
        Some(AxisValue {
            origin: frame.origin,
            direction: frame.z_axis,
        }),
    ))
}

/// Returns the sketch plane construction for `linear_extrude` (the local XY
/// plane transformed by the outer rigid 3D frame).
pub(crate) fn make_extrude_plane_frame(outer_xform: &Mat4) -> Option<Construction<kinds::Frame>> {
    if outer_xform.is_identity() {
        let origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))?;
        let x_axis = UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))?;
        let y_axis = UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0))?;
        let z_axis = UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0))?;
        Some(Construction::new(
            Vec::new(),
            Some(FrameValue {
                origin,
                x_axis,
                y_axis,
                z_axis,
            }),
        ))
    } else {
        outer_xform.rigid_frame()
    }
}

/// Materializes CADIR [`Sketch`], [`SketchEntity<Planar>`] records, and
/// [`PickTarget::SketchLoopRegion`] references for a list of validated 2D regions.
pub(crate) fn build_sketch_records(
    sketch_id: SketchId,
    owner: FeatureId,
    name: Option<String>,
    plane_frame: Construction<kinds::Frame>,
    regions: &[Region2D],
    entity_prefix: &str,
) -> Option<(Sketch, Vec<SketchEntity<Planar>>, Vec<PickTarget>)> {
    let mut entities = Vec::new();
    let mut loops = Vec::new();
    let mut picks = Vec::with_capacity(regions.len());
    let mut next_ent = 0usize;

    for region in regions {
        if loops.len() >= MAX_SKETCH_LOOPS {
            return None;
        }
        let outer_idx = u32::try_from(loops.len()).ok()?;
        let outer_uses = emit_loop_entities(
            &region.outer,
            &sketch_id,
            entity_prefix,
            &mut next_ent,
            &mut entities,
        )?;
        loops.push(SketchLoop::Boundary(outer_uses));

        let mut hole_indices = Vec::with_capacity(region.holes.len());
        for hole in &region.holes {
            if loops.len() >= MAX_SKETCH_LOOPS {
                return None;
            }
            let h_idx = u32::try_from(loops.len()).ok()?;
            let hole_uses = emit_loop_entities(
                hole,
                &sketch_id,
                entity_prefix,
                &mut next_ent,
                &mut entities,
            )?;
            loops.push(SketchLoop::Boundary(hole_uses));
            hole_indices.push(h_idx);
        }

        picks.push(PickTarget::SketchLoopRegion {
            sketch: sketch_id.clone(),
            outer: outer_idx,
            holes: hole_indices,
        });
    }

    let sketch = Sketch {
        name,
        origin: Some(SketchOrigin::Stored),
        loops,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        ..Sketch::new(
            sketch_id,
            owner,
            SketchPlane::Placed(Box::new(plane_frame)),
            SketchSolve {
                state: Some(SolveState::Full),
                ..SketchSolve::new(EvaluationStatus::Current)
            },
        )
    };

    Some((sketch, entities, picks))
}

fn emit_loop_entities(
    lp: &Loop2D,
    sketch_id: &SketchId,
    prefix: &str,
    next_ent: &mut usize,
    out: &mut Vec<SketchEntity<Planar>>,
) -> Option<Vec<BoundaryUse>> {
    match lp {
        Loop2D::Circle { center, radius } => {
            if *next_ent >= MAX_SKETCH_ENTITIES {
                return None;
            }
            let eid = SketchEntityId::mint(format!("{prefix}_e{next_ent}")).ok()?;
            *next_ent = next_ent.checked_add(1)?;
            let curve = PlanarCurve::Circle {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                radius: PositiveLength::new(*radius)?,
            };
            out.push(SketchEntity {
                construction: Some(false),
                ..SketchEntity::new(
                    eid.clone(),
                    sketch_id.clone(),
                    EntityDefinition::Free(curve),
                )
            });
            Some(vec![BoundaryUse {
                reversed: Some(false),
                ..BoundaryUse::whole(eid)
            }])
        }
        Loop2D::Ellipse {
            center,
            major,
            radii: [r_maj, r_min],
        } => {
            if *next_ent >= MAX_SKETCH_ENTITIES {
                return None;
            }
            let (maj, min) = if r_maj >= r_min {
                (*r_maj, *r_min)
            } else {
                (*r_min, *r_maj)
            };
            let eid = SketchEntityId::mint(format!("{prefix}_e{next_ent}")).ok()?;
            *next_ent = next_ent.checked_add(1)?;
            let curve = PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                major: UnitVector2::new(*major)?,
                radii: [PositiveLength::new(maj)?, PositiveLength::new(min)?],
                range: None,
            };
            out.push(SketchEntity {
                construction: Some(false),
                ..SketchEntity::new(
                    eid.clone(),
                    sketch_id.clone(),
                    EntityDefinition::Free(curve),
                )
            });
            Some(vec![BoundaryUse {
                reversed: Some(false),
                ..BoundaryUse::whole(eid)
            }])
        }
        Loop2D::Polygon { vertices } => {
            let mut uses = Vec::with_capacity(vertices.len());
            for i in 0..vertices.len() {
                if *next_ent >= MAX_SKETCH_ENTITIES {
                    return None;
                }
                let next_i = next_wrap(i, vertices.len())?;
                let a = vertices[i];
                let b = vertices[next_i];
                let eid = SketchEntityId::mint(format!("{prefix}_e{next_ent}")).ok()?;
                *next_ent = next_ent.checked_add(1)?;
                let curve = PlanarCurve::Line {
                    start: FinitePoint2::new(Point2::new(a[0], a[1]))?,
                    end: FinitePoint2::new(Point2::new(b[0], b[1]))?,
                };
                out.push(SketchEntity {
                    construction: Some(false),
                    ..SketchEntity::new(
                        eid.clone(),
                        sketch_id.clone(),
                        EntityDefinition::Free(curve),
                    )
                });
                uses.push(BoundaryUse {
                    reversed: Some(false),
                    ..BoundaryUse::whole(eid)
                });
            }
            Some(uses)
        }
    }
}

fn clean_transformed_loop(raw: &[[f64; 2]], xform: &Mat2D) -> Option<Vec<[f64; 2]>> {
    if raw.len() < 3 {
        return None;
    }
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(raw.len());
    for pt in raw {
        let mapped = xform.apply(*pt)?;
        if let Some(prev) = out.last() {
            if dist_sq(*prev, mapped) <= GEOM_TOL * GEOM_TOL {
                continue;
            }
        }
        out.push(mapped);
    }
    if out.len() >= 2 && dist_sq(out[0], out[out.len().checked_sub(1)?]) <= GEOM_TOL * GEOM_TOL {
        out.pop();
    }
    if out.len() < 3 || signed_area(&out).abs() <= GEOM_TOL {
        return None;
    }
    Some(out)
}

pub(crate) fn dist_sq(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

pub(crate) fn next_wrap(i: usize, len: usize) -> Option<usize> {
    let next = i.checked_add(1)?;
    if next >= len {
        Some(0)
    } else {
        Some(next)
    }
}

pub(crate) fn signed_area(vertices: &[[f64; 2]]) -> f64 {
    let n = vertices.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    for i in 0..n {
        let Some(j) = next_wrap(i, n) else {
            return 0.0;
        };
        sum += vertices[i][0] * vertices[j][1] - vertices[j][0] * vertices[i][1];
    }
    sum * 0.5
}

pub(crate) fn point_in_polygon(p: [f64; 2], vertices: &[[f64; 2]]) -> bool {
    let n = vertices.len();
    let mut inside = false;
    let Some(mut j) = n.checked_sub(1) else {
        return false;
    };
    for i in 0..n {
        let vi = vertices[i];
        let vj = vertices[j];
        let straddles = (vi[1] > p[1]) != (vj[1] > p[1]);
        if straddles {
            let x_cross = (vj[0] - vi[0]) * (p[1] - vi[1]) / (vj[1] - vi[1]) + vi[0];
            if p[0] < x_cross {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn bboxes_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] + AXIS_TOL
        && a[2] >= b[0] - AXIS_TOL
        && a[1] <= b[3] + AXIS_TOL
        && a[3] >= b[1] - AXIS_TOL
}

pub(crate) fn loops_disjoint(a: &Loop2D, b: &Loop2D) -> bool {
    if !bboxes_overlap(a.bbox(), b.bbox()) {
        return true;
    }
    if loops_cross(a, b) {
        return false;
    }
    !a.contains_point(b.sample_point()) && !b.contains_point(a.sample_point())
}

pub(crate) fn loops_cross(a: &Loop2D, b: &Loop2D) -> bool {
    match (a, b) {
        (
            Loop2D::Circle {
                center: ca,
                radius: ra,
            },
            Loop2D::Circle {
                center: cb,
                radius: rb,
            },
        ) => {
            let d = dist_sq(*ca, *cb).sqrt();
            d <= ra + rb + AXIS_TOL && d + AXIS_TOL >= (ra - rb).abs()
        }
        (Loop2D::Ellipse { .. }, _) | (_, Loop2D::Ellipse { .. }) => {
            let (Some(va), Some(vb)) = (
                a.to_ccw_vertices(DEFAULT_CURVE_SEGMENTS),
                b.to_ccw_vertices(DEFAULT_CURVE_SEGMENTS),
            ) else {
                return true;
            };
            loops_cross(
                &Loop2D::Polygon { vertices: va },
                &Loop2D::Polygon { vertices: vb },
            )
        }
        (Loop2D::Polygon { vertices: va }, Loop2D::Polygon { vertices: vb }) => {
            for i in 0..va.len() {
                let Some(ni) = next_wrap(i, va.len()) else {
                    return true;
                };
                for j in 0..vb.len() {
                    let Some(nj) = next_wrap(j, vb.len()) else {
                        return true;
                    };
                    if segments_intersect(va[i], va[ni], vb[j], vb[nj]) {
                        return true;
                    }
                }
            }
            false
        }
        (Loop2D::Circle { center, radius }, Loop2D::Polygon { vertices })
        | (Loop2D::Polygon { vertices }, Loop2D::Circle { center, radius }) => {
            for i in 0..vertices.len() {
                let Some(ni) = next_wrap(i, vertices.len()) else {
                    return true;
                };
                let d_sq = point_segment_dist_sq(*center, vertices[i], vertices[ni]);
                if d_sq <= (radius + AXIS_TOL) * (radius + AXIS_TOL) {
                    return true;
                }
            }
            false
        }
    }
}

pub(crate) fn point_segment_dist_sq(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;
    if len_sq <= GEOM_TOL {
        return dist_sq(p, a);
    }
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len_sq).clamp(0.0, 1.0);
    let cx = a[0] + t * abx;
    let cy = a[1] + t * aby;
    dist_sq(p, [cx, cy])
}

pub(crate) fn segments_intersect(a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2]) -> bool {
    let o1 = orient(a1, a2, b1);
    let o2 = orient(a1, a2, b2);
    let o3 = orient(b1, b2, a1);
    let o4 = orient(b1, b2, a2);
    if ((o1 > AXIS_TOL && o2 < -AXIS_TOL) || (o1 < -AXIS_TOL && o2 > AXIS_TOL))
        && ((o3 > AXIS_TOL && o4 < -AXIS_TOL) || (o3 < -AXIS_TOL && o4 > AXIS_TOL))
    {
        return true;
    }
    (o1.abs() <= AXIS_TOL && on_segment(a1, b1, a2))
        || (o2.abs() <= AXIS_TOL && on_segment(a1, b2, a2))
        || (o3.abs() <= AXIS_TOL && on_segment(b1, a1, b2))
        || (o4.abs() <= AXIS_TOL && on_segment(b1, a2, b2))
}

pub(crate) fn orient(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn on_segment(a: [f64; 2], p: [f64; 2], b: [f64; 2]) -> bool {
    p[0] <= a[0].max(b[0]) + AXIS_TOL
        && p[0] >= a[0].min(b[0]) - AXIS_TOL
        && p[1] <= a[1].max(b[1]) + AXIS_TOL
        && p[1] >= a[1].min(b[1]) - AXIS_TOL
}

#[cfg(test)]
mod tests {
    use super::{
        circle_region, polygon_regions, regions_are_disjoint, regions_are_positive_x, signed_area,
        square_region, Loop2D,
    };
    use crate::eval::{Mat2D, Mat4};

    #[test]
    fn polygon_with_hole_orients_outer_ccw_and_hole_cw() {
        let pts = [
            [0.0, 0.0],
            [0.0, 10.0],
            [10.0, 10.0],
            [10.0, 0.0],
            [2.0, 2.0],
            [8.0, 2.0],
            [8.0, 8.0],
            [2.0, 8.0],
        ];
        let paths = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let identity = Mat4::IDENTITY.planar_xy_transform().expect("xy");
        let regions = polygon_regions(&pts, Some(&paths), &identity).expect("regions");
        assert_eq!(regions.len(), 1);
        let Loop2D::Polygon { ref vertices } = regions[0].outer else {
            panic!("expected polygon outer");
        };
        assert!(signed_area(vertices) > 0.0);
        assert_eq!(regions[0].holes.len(), 1);
        let Loop2D::Polygon {
            vertices: ref hole_verts,
        } = regions[0].holes[0]
        else {
            panic!("expected polygon hole");
        };
        assert!(signed_area(hole_verts) < 0.0);
    }

    #[test]
    fn disjointness_and_positive_x_checks() {
        let id = Mat4::IDENTITY.planar_xy_transform().expect("xy");
        let r1 = square_region([4.0, 4.0], false, &id).expect("r1");
        let r2 = circle_region(
            2.0,
            &Mat2D {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                tx: 10.0,
                ty: 2.0,
            },
        )
        .expect("r2");
        assert!(regions_are_disjoint(&[r1.clone(), r2.clone()]));
        assert!(regions_are_positive_x(&[r1.clone(), r2]));

        let r_overlap = square_region([4.0, 4.0], true, &id).expect("overlap");
        assert!(!regions_are_disjoint(&[r1, r_overlap.clone()]));
        assert!(!regions_are_positive_x(&[r_overlap]));
    }
}
