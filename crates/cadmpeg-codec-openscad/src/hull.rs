// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust 3D convex hull construction for `OpenSCAD` `hull()`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};

/// Maximum input points accepted by the 3D convex hull builder.
// resource-cap: MAX_HULL_POINTS = 2
pub(crate) const MAX_HULL_POINTS: usize = 8_192;

/// Maximum triangular faces permitted in a 3D convex hull output mesh.
// resource-cap: MAX_HULL_FACES = 2
const MAX_HULL_FACES: usize = 16_384;

/// Relative scale factor for coplanarity and duplicate-point tolerances.
const HULL_REL_TOL: f64 = 1e-9;

/// Relative distance factor for classifying a point outside an existing hull face.
const PLANE_TOL_FACTOR: f64 = 1e-8;

/// Minimum enclosed signed volume accepted for a valid 3D convex hull.
const MIN_HULL_VOLUME: f64 = 1e-12;

#[derive(Clone, Copy)]
struct HullFace {
    verts: [usize; 3],
    normal: Vector3,
    offset: f64,
    alive: bool,
}

impl HullFace {
    fn from_verts(pts: &[Point3], a: usize, b: usize, c: usize) -> Option<Self> {
        let pa = pts[a];
        let pb = pts[b];
        let pc = pts[c];
        let e1 = Vector3::new(pb.x - pa.x, pb.y - pa.y, pb.z - pa.z);
        let e2 = Vector3::new(pc.x - pa.x, pc.y - pa.y, pc.z - pa.z);
        let cross = e1.cross(e2);
        let len = cross.norm();
        if !len.is_finite() || len <= 1e-15 {
            return None;
        }
        let normal = Vector3::new(cross.x / len, cross.y / len, cross.z / len);
        let offset = normal.x * pa.x + normal.y * pa.y + normal.z * pa.z;
        if !offset.is_finite() {
            return None;
        }
        Some(Self {
            verts: [a, b, c],
            normal,
            offset,
            alive: true,
        })
    }

    fn signed_dist(&self, p: Point3) -> f64 {
        self.normal.x * p.x + self.normal.y * p.y + self.normal.z * p.z - self.offset
    }
}

/// Computes the watertight, outward-oriented 3D convex hull of `raw_points`.
/// Returns compacted `(vertices, triangles)` or `None` for degenerate,
/// coplanar, collinear, or oversized point sets.
pub(crate) fn convex_hull_3d(raw_points: &[Point3]) -> Option<(Vec<Point3>, Vec<[u32; 3]>)> {
    if raw_points.len() < 4 || raw_points.len() > MAX_HULL_POINTS {
        return None;
    }

    // Compute bounding box scale for scale-relative geometric tolerances.
    let mut min_p = raw_points[0];
    let mut max_p = raw_points[0];
    for &p in raw_points {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            return None;
        }
        min_p.x = min_p.x.min(p.x);
        min_p.y = min_p.y.min(p.y);
        min_p.z = min_p.z.min(p.z);
        max_p.x = max_p.x.max(p.x);
        max_p.y = max_p.y.max(p.y);
        max_p.z = max_p.z.max(p.z);
    }
    let scale = Vector3::new(max_p.x - min_p.x, max_p.y - min_p.y, max_p.z - min_p.z)
        .norm()
        .max(1.0);
    let dedup_tol = scale * HULL_REL_TOL;
    let plane_tol = scale * PLANE_TOL_FACTOR;

    // Deduplicate near-coincident points via quantized grid hash.
    let inv_tol = 1.0 / dedup_tol;
    let mut seen: BTreeSet<(i64, i64, i64)> = BTreeSet::new();
    let mut pts: Vec<Point3> = Vec::with_capacity(raw_points.len());
    for &p in raw_points {
        let kx = format!("{:.0}", (p.x * inv_tol).round())
            .parse::<i64>()
            .ok()?;
        let ky = format!("{:.0}", (p.y * inv_tol).round())
            .parse::<i64>()
            .ok()?;
        let kz = format!("{:.0}", (p.z * inv_tol).round())
            .parse::<i64>()
            .ok()?;
        if seen.insert((kx, ky, kz)) {
            pts.push(p);
        }
    }
    if pts.len() < 4 {
        return None;
    }

    // Build initial non-degenerate tetrahedron from extreme points.
    let [i0, i1, i2, i3] = initial_tetrahedron(&pts, plane_tol)?;
    let interior = Point3::new(
        (pts[i0].x + pts[i1].x + pts[i2].x + pts[i3].x) * 0.25,
        (pts[i0].y + pts[i1].y + pts[i2].y + pts[i3].y) * 0.25,
        (pts[i0].z + pts[i1].z + pts[i2].z + pts[i3].z) * 0.25,
    );

    let mut faces: Vec<HullFace> = Vec::with_capacity(128);
    for [a, b, c] in [[i0, i1, i2], [i0, i1, i3], [i1, i2, i3], [i2, i0, i3]] {
        let mut face = HullFace::from_verts(&pts, a, b, c)?;
        if face.signed_dist(interior) > 0.0 {
            face = HullFace::from_verts(&pts, a, c, b)?;
        }
        faces.push(face);
    }

    // Incremental hull insertion: for each remaining point strictly outside at
    // least one alive face, remove all visible faces and stitch a cone of new
    // faces from the oriented horizon boundary edges to the point.
    for (p_idx, &p) in pts.iter().enumerate() {
        if p_idx == i0 || p_idx == i1 || p_idx == i2 || p_idx == i3 {
            continue;
        }
        let mut visible: Vec<usize> = Vec::new();
        for (f_idx, face) in faces.iter().enumerate() {
            if face.alive && face.signed_dist(p) > plane_tol {
                visible.push(f_idx);
            }
        }
        if visible.is_empty() {
            continue;
        }

        // Count directed edges of visible faces; horizon edges are those whose
        // reversed twin is NOT also on a visible face.
        let mut edge_set: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for &f_idx in &visible {
            let [a, b, c] = faces[f_idx].verts;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let entry = edge_set.entry((u, v)).or_insert(0);
                *entry = entry.checked_add(1)?;
            }
            faces[f_idx].alive = false;
        }

        let mut horizon: Vec<(usize, usize)> = Vec::new();
        for &(u, v) in edge_set.keys() {
            if !edge_set.contains_key(&(v, u)) {
                horizon.push((u, v));
            }
        }
        if horizon.is_empty() {
            continue;
        }

        for (u, v) in horizon {
            let mut face = HullFace::from_verts(&pts, u, v, p_idx)?;
            if face.signed_dist(interior) > 0.0 {
                face = HullFace::from_verts(&pts, v, u, p_idx)?;
            }
            if faces.len() >= MAX_HULL_FACES {
                // Compact dead faces before giving up on cap.
                faces.retain(|f| f.alive);
                if faces.len() >= MAX_HULL_FACES {
                    return None;
                }
            }
            faces.push(face);
        }
    }

    // Compact referenced vertices and emit outward-oriented triangles.
    let mut remap: BTreeMap<usize, u32> = BTreeMap::new();
    let mut out_verts: Vec<Point3> = Vec::new();
    let mut out_tris: Vec<[u32; 3]> = Vec::new();
    for face in faces.into_iter().filter(|f| f.alive) {
        let mut tri = [0u32; 3];
        for (slot, &orig) in tri.iter_mut().zip(&face.verts) {
            let mapped = if let Some(&idx) = remap.get(&orig) {
                idx
            } else {
                let idx = u32::try_from(out_verts.len()).ok()?;
                out_verts.push(pts[orig]);
                remap.insert(orig, idx);
                idx
            };
            *slot = mapped;
        }
        if tri[0] != tri[1] && tri[1] != tri[2] && tri[2] != tri[0] {
            out_tris.push(tri);
        }
    }

    if out_verts.len() < 4 || out_tris.len() < 4 {
        return None;
    }
    // Sanity check positive enclosed volume (outward winding).
    let vol = signed_volume(&out_verts, &out_tris);
    if !vol.is_finite() || vol <= MIN_HULL_VOLUME {
        return None;
    }
    Some((out_verts, out_tris))
}

fn initial_tetrahedron(pts: &[Point3], tol: f64) -> Option<[usize; 4]> {
    // 1. Pair with maximal span along X (or Y/Z fallback).
    let mut i0 = 0usize;
    let mut i1 = 0usize;
    for (idx, &p) in pts.iter().enumerate() {
        if p.x < pts[i0].x {
            i0 = idx;
        }
        if p.x > pts[i1].x {
            i1 = idx;
        }
    }
    let mut best_dist = point_dist(pts[i0], pts[i1]);
    if best_dist <= tol {
        for (idx, &p) in pts.iter().enumerate() {
            let d = point_dist(pts[0], p);
            if d > best_dist {
                best_dist = d;
                i0 = 0;
                i1 = idx;
            }
        }
    }
    if best_dist <= tol {
        return None;
    }

    // 2. Point farthest from line (i0, i1).
    let p0 = pts[i0];
    let line_dir = Vector3::new(pts[i1].x - p0.x, pts[i1].y - p0.y, pts[i1].z - p0.z);
    let mut i2 = i0;
    let mut max_line_area = 0.0_f64;
    for (idx, &p) in pts.iter().enumerate() {
        if idx == i0 || idx == i1 {
            continue;
        }
        let v = Vector3::new(p.x - p0.x, p.y - p0.y, p.z - p0.z);
        let area = line_dir.cross(v).norm();
        if area > max_line_area {
            max_line_area = area;
            i2 = idx;
        }
    }
    if max_line_area <= tol * best_dist {
        return None;
    }

    // 3. Point farthest from plane (i0, i1, i2).
    let base = HullFace::from_verts(pts, i0, i1, i2)?;
    let mut i3 = i0;
    let mut max_plane_dist = 0.0_f64;
    for (idx, &p) in pts.iter().enumerate() {
        if idx == i0 || idx == i1 || idx == i2 {
            continue;
        }
        let d = base.signed_dist(p).abs();
        if d > max_plane_dist {
            max_plane_dist = d;
            i3 = idx;
        }
    }
    if max_plane_dist <= tol {
        return None;
    }
    Some([i0, i1, i2, i3])
}

fn point_dist(a: Point3, b: Point3) -> f64 {
    Vector3::new(b.x - a.x, b.y - a.y, b.z - a.z).norm()
}

pub(crate) fn signed_volume(verts: &[Point3], tris: &[[u32; 3]]) -> f64 {
    let mut sum = 0.0_f64;
    for &[a, b, c] in tris {
        let (Ok(ia), Ok(ib), Ok(ic)) = (usize::try_from(a), usize::try_from(b), usize::try_from(c))
        else {
            return 0.0;
        };
        let pa = verts[ia];
        let pb = verts[ib];
        let pc = verts[ic];
        let va = Vector3::new(pa.x, pa.y, pa.z);
        let vb = Vector3::new(pb.x, pb.y, pb.z);
        let vc = Vector3::new(pc.x, pc.y, pc.z);
        sum += va.dot(vb.cross(vc));
    }
    sum / 6.0
}

impl crate::decode::Lowerer<'_> {
    pub(crate) fn try_lower_hull_3d(
        &mut self,
        call: &crate::ast::CallStmt,
        xform: crate::eval::Mat4,
        color: Option<cadmpeg_ir::topology::Color>,
        depth: usize,
    ) -> Result<Option<Vec<cadmpeg_ir::design::ids::FeatureId>>, cadmpeg_core::CodecError> {
        let mut points: Vec<Point3> = Vec::new();
        if !self.collect_hull_points_block(&call.children, xform, depth, &mut points) {
            return Ok(None);
        }
        let Some((verts, tris)) = convex_hull_3d(&points) else {
            return Ok(None);
        };
        let Some(mesh) = crate::extrude_mesh::build_corner_shaded_mesh(verts, tris) else {
            return Ok(None);
        };
        let fid = self.emit_generated_mesh("hull", mesh, color, call)?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn collect_hull_points_block(
        &mut self,
        stmts: &[crate::ast::Stmt],
        xform: crate::eval::Mat4,
        depth: usize,
        out: &mut Vec<Point3>,
    ) -> bool {
        let Some(next_depth) = depth.checked_add(1) else {
            return false;
        };
        if next_depth >= crate::decode::MAX_LOWER_DEPTH || out.len() > MAX_HULL_POINTS {
            return false;
        }
        let saved_env = self.env.clone();
        let mut local_order = Vec::new();
        let mut local_defs: BTreeMap<String, &crate::ast::Expr> = BTreeMap::new();
        for stmt in stmts {
            if let crate::ast::Stmt::Assign { name, value, .. } = stmt {
                if !local_defs.contains_key(name) {
                    local_order.push(name.clone());
                }
                local_defs.insert(name.clone(), value);
            }
        }
        for name in local_order {
            if let Some(expr) = local_defs.get(&name) {
                let Ok(val) = self.env.eval_checked(expr, &mut self.eval_budget) else {
                    self.env = saved_env;
                    return false;
                };
                self.env.insert_scoped(name, val);
            }
        }
        let mut ok = true;
        for stmt in stmts {
            match stmt {
                crate::ast::Stmt::Assign { .. }
                | crate::ast::Stmt::ModuleDecl { .. }
                | crate::ast::Stmt::FunctionDecl { .. } => {}
                _ => {
                    if !self.collect_hull_points_stmt(stmt, xform, next_depth, out) {
                        ok = false;
                        break;
                    }
                }
            }
        }
        self.env = saved_env;
        ok
    }

    fn collect_hull_points_stmt(
        &mut self,
        stmt: &crate::ast::Stmt,
        xform: crate::eval::Mat4,
        depth: usize,
        out: &mut Vec<Point3>,
    ) -> bool {
        use crate::ast::{ControlKind, Stmt};
        if depth >= crate::decode::MAX_LOWER_DEPTH || out.len() > MAX_HULL_POINTS {
            return false;
        }
        match stmt {
            Stmt::Block { statements, .. } => {
                self.collect_hull_points_block(statements, xform, depth, out)
            }
            Stmt::Control {
                kind,
                header_args,
                body,
                else_body,
                ..
            } => match kind {
                ControlKind::If => {
                    if header_args.len() != 1 || header_args[0].name.is_some() {
                        return false;
                    }
                    let Ok(cond) = self
                        .env
                        .eval_checked(&header_args[0].value, &mut self.eval_budget)
                    else {
                        return false;
                    };
                    if cond.truthy() {
                        self.collect_hull_points_block(body, xform, depth, out)
                    } else if let Some(eb) = else_body {
                        self.collect_hull_points_block(eb, xform, depth, out)
                    } else {
                        true
                    }
                }
                ControlKind::For => {
                    let Some(bindings) = self.eval_for_bindings(header_args) else {
                        return false;
                    };
                    self.collect_hull_for(&bindings, body, xform, depth, out)
                }
                ControlKind::Let | ControlKind::AssignLegacy => {
                    let saved = self.env.clone();
                    for b in header_args {
                        let Some(name) = &b.name else {
                            self.env = saved;
                            return false;
                        };
                        let Ok(val) = self.env.eval_checked(&b.value, &mut self.eval_budget) else {
                            self.env = saved;
                            return false;
                        };
                        self.env.insert_scoped(name.clone(), val);
                    }
                    let ok = self.collect_hull_points_block(body, xform, depth, out);
                    self.env = saved;
                    ok
                }
                ControlKind::IntersectionFor => false,
            },
            Stmt::Call(call) => self.collect_hull_points_call(call, xform, depth, out),
            _ => false,
        }
    }

    fn collect_hull_for(
        &mut self,
        bindings: &[(String, Vec<crate::eval::Value>)],
        body: &[crate::ast::Stmt],
        xform: crate::eval::Mat4,
        depth: usize,
        out: &mut Vec<Point3>,
    ) -> bool {
        let Some(((name, items), rest)) = bindings.split_first() else {
            return self.collect_hull_points_block(body, xform, depth, out);
        };
        let saved = self.env.clone();
        for item in items {
            self.env.insert_scoped(name.clone(), item.clone());
            if !self.collect_hull_for(rest, body, xform, depth, out) {
                self.env = saved;
                return false;
            }
        }
        self.env = saved;
        true
    }

    fn collect_hull_points_call(
        &mut self,
        call: &crate::ast::CallStmt,
        xform: crate::eval::Mat4,
        depth: usize,
        out: &mut Vec<Point3>,
    ) -> bool {
        use crate::ast::BuiltinKind;
        use crate::decode::ChildFrame;
        use crate::eval::{Mat4, Value, MAX_EVAL_DEPTH};
        use crate::extrude_mesh;
        if call.modifiers.is_disabled() {
            return true;
        }
        let Some(builtin) = BuiltinKind::from_name(&call.name) else {
            let Some(mod_def) = self.modules.get(&call.name).cloned() else {
                return false;
            };
            if self.child_stack.len() >= MAX_EVAL_DEPTH {
                return false;
            }
            let Ok(mut callee_env) =
                self.env
                    .bind_call_params(&mod_def.params, &call.args, 0, &mut self.eval_budget)
            else {
                return false;
            };
            let caller_env = std::mem::replace(&mut self.env, callee_env.clone());
            if let Ok(cnt) = u32::try_from(call.children.len()) {
                callee_env.insert_scoped("$children".to_owned(), Value::Number(f64::from(cnt)));
                self.env = callee_env;
            }
            self.child_stack.push(ChildFrame {
                stmts: call.children.clone(),
                env: caller_env.clone(),
            });
            let ok = self.collect_hull_points_block(&mod_def.body, xform, depth, out);
            self.child_stack.pop();
            self.env = caller_env;
            return ok;
        };

        match builtin {
            BuiltinKind::Group
            | BuiltinKind::Union
            | BuiltinKind::Color
            | BuiltinKind::Render
            | BuiltinKind::Echo
            | BuiltinKind::Hull => {
                self.collect_hull_points_block(&call.children, xform, depth, out)
            }
            BuiltinKind::Translate
            | BuiltinKind::Rotate
            | BuiltinKind::Scale
            | BuiltinKind::Mirror
            | BuiltinKind::Multmatrix => {
                let Some(step) = self.eval_transform(builtin, &call.args) else {
                    return false;
                };
                let Some(composed) = xform.mul(&step) else {
                    return false;
                };
                self.collect_hull_points_block(&call.children, composed, depth, out)
            }
            BuiltinKind::Cube => {
                let size_val = self
                    .arg_value(&call.args, "size", 0)
                    .and_then(|v| v.as_vec3_uniform())
                    .unwrap_or([1.0, 1.0, 1.0]);
                let center = self
                    .arg_value(&call.args, "center", 1)
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let eff = if center {
                    let Some(shift) = Mat4::translate([
                        -size_val[0] * 0.5,
                        -size_val[1] * 0.5,
                        -size_val[2] * 0.5,
                    ])
                    .and_then(|s| xform.mul(&s)) else {
                        return false;
                    };
                    shift
                } else {
                    xform
                };
                extrude_mesh::sample_box_points(size_val, &eff, out)
            }
            BuiltinKind::Sphere => {
                let r = if let Some(d) = self
                    .named_arg_value(&call.args, "d")
                    .and_then(|v| v.as_f64())
                {
                    d * 0.5
                } else {
                    self.arg_value(&call.args, "r", 0)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0)
                };
                let segs =
                    extrude_mesh::resolve_segments(&self.env, &call.args, &mut self.eval_budget, r);
                extrude_mesh::sample_sphere_points(r, &xform, segs, out)
            }
            BuiltinKind::Cylinder => {
                let h = self
                    .arg_value(&call.args, "h", 0)
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                let (r1, r2) = self.eval_cylinder_radii(&call.args);
                let center = self
                    .named_arg_value(&call.args, "center")
                    .or_else(|| self.positional_arg_value(&call.args, 3))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let eff = if center {
                    let Some(shift) =
                        Mat4::translate([0.0, 0.0, -h * 0.5]).and_then(|s| xform.mul(&s))
                    else {
                        return false;
                    };
                    shift
                } else {
                    xform
                };
                let segs = extrude_mesh::resolve_segments(
                    &self.env,
                    &call.args,
                    &mut self.eval_budget,
                    r1.max(r2),
                );
                extrude_mesh::sample_cylinder_points(h, r1, r2, &eff, segs, out)
            }
            BuiltinKind::Polyhedron => {
                let Some(points_val) = self.arg_value(&call.args, "points", 0) else {
                    return false;
                };
                let Some(raw_pts) = points_val.as_vec() else {
                    return false;
                };
                for pt in raw_pts {
                    let Some(coords) = pt.as_vec3() else {
                        return false;
                    };
                    let Some(world) = xform.transform_point(coords) else {
                        return false;
                    };
                    out.push(world);
                    if out.len() > MAX_HULL_POINTS {
                        return false;
                    }
                }
                true
            }
            BuiltinKind::Children => {
                let Some(frame) = self.child_stack.pop() else {
                    return true;
                };
                let mod_env = self.env.clone();
                self.env = frame.env.with_dynamic_from(&mod_env);
                let ok = self.collect_hull_points_block(&frame.stmts, xform, depth, out);
                self.env = mod_env;
                self.child_stack.push(frame);
                ok
            }
            _ => false,
        }
    }
}
