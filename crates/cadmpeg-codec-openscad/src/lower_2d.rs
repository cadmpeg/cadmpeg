// SPDX-License-Identifier: Apache-2.0
//! 2D CSG region collection, exact CADIR `Sketch`/`Extrude`/`Revolve` lowering,
//! and twisted/scaled `linear_extrude` mesh generation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin, Revolve};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOptions, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picked};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::topology::Color;

use crate::ast::{BuiltinKind, CallStmt, ControlKind, Expr, Stmt};
use crate::csg2d::{self, BoolOp2D, OffsetMode};
use crate::decode::{
    checked_inc, ChildFrame, Lowerer, EXTRUDE_TOL, MAX_LOWERED_FEATURES, MAX_LOWER_DEPTH,
};
use crate::decode_meta::{add_modifier_options, collect_tessellation_hint_args};
use crate::eval::{Mat4, Value, MAX_EVAL_DEPTH};
use crate::extrude_mesh;
use crate::sketch::{self, Region2D, DEFAULT_CURVE_SEGMENTS};

impl Lowerer<'_> {
    pub(crate) fn try_lower_linear_extrude(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        color: Option<Color>,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let Some(height) = self
            .arg_value(&call.args, "height", 0)
            .and_then(|v| v.as_f64())
        else {
            return Ok(None);
        };
        let Some(pos_h) = PositiveLength::new(height) else {
            return Ok(None);
        };
        let twist_deg = match self.named_arg_value(&call.args, "twist") {
            Some(v) => match v.as_f64() {
                Some(t) => t,
                None => return Ok(None),
            },
            None => 0.0,
        };
        let scale = match self.named_arg_value(&call.args, "scale") {
            Some(v) => match v.as_vec2_uniform() {
                Some(sv) => sv,
                None => return Ok(None),
            },
            None => [1.0, 1.0],
        };
        let center = match self.named_arg_value(&call.args, "center") {
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => return Ok(None),
            },
            None => false,
        };

        let curve_segs =
            extrude_mesh::resolve_segments(&self.env, &call.args, &mut self.eval_budget, 10.0);
        let mut raw_regions = Vec::new();
        if !self.collect_2d_regions_block(
            &call.children,
            Mat4::IDENTITY,
            depth,
            curve_segs,
            &mut raw_regions,
        ) || raw_regions.is_empty()
        {
            return Ok(None);
        }
        let Some(regions) = csg2d::union_regions(raw_regions, curve_segs) else {
            return Ok(None);
        };
        if regions.is_empty() || !sketch::regions_are_disjoint(&regions) {
            return Ok(None);
        }

        let is_straight = twist_deg.abs() <= EXTRUDE_TOL
            && (scale[0] - 1.0).abs() <= EXTRUDE_TOL
            && (scale[1] - 1.0).abs() <= EXTRUDE_TOL;

        if is_straight {
            if let Some(plane_frame) = sketch::make_extrude_plane_frame(&xform) {
                let Some((picks, _sketch_fid)) = self.emit_sketch_feature(
                    Some("linear_extrude_sketch".to_owned()),
                    plane_frame,
                    &regions,
                )?
                else {
                    return Ok(None);
                };

                let profile = OrderedSelection::named(Anchor::Input, picks).map_err(|err| {
                    CodecError::Malformed(format!(
                        "invalid linear_extrude profile selection: {err}"
                    ))
                })?;
                let span = if center {
                    Span::symmetric(
                        Dimension::Literal(Length::from(pos_h)),
                        SymmetricMeasure::Total,
                    )
                } else {
                    Span::one_side(Limit::Amount(Dimension::Literal(Length::from(pos_h))))
                };
                let mut opts = NativeOptions::new();
                add_modifier_options(call, &mut opts);

                checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
                let extrude = FeatureOperation::Extrude(Box::new(Extrude {
                    direction: Some(ExtrudeDirection::ProfileNormal {
                        reversed: Some(Dimension::Literal(false)),
                    }),
                    origin: Some(ExtrudeOrigin::ProfilePlane),
                    span: Some(span),
                    native_options: opts,
                    ..Extrude::new(
                        profile,
                        SolidOutput {
                            body: Some(BodyForm::Solid),
                            boolean: Some(Boolean::NewBody),
                            ..SolidOutput::new()
                        },
                    )
                }));
                let fid = self.push_feature(Some("linear_extrude".to_owned()), extrude, None)?;
                return Ok(Some(fid.into_iter().collect()));
            }
        }

        // Twisted, scaled, or non-rigidly placed linear_extrude -> watertight
        // outward-oriented closed tessellation mesh.
        let slices = self.resolve_extrude_slices(&call.args, twist_deg);
        let mesh_params = extrude_mesh::ExtrudeMeshParams {
            height,
            center,
            twist_deg,
            scale,
            slices,
            curve_segs,
        };
        let Some((verts, tris)) =
            extrude_mesh::build_linear_extrude_mesh(&regions, &mesh_params, &xform)
        else {
            return Ok(None);
        };
        let Some(mesh) = extrude_mesh::build_corner_shaded_mesh(verts, tris) else {
            return Ok(None);
        };
        checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
        let fid = self.emit_generated_mesh("linear_extrude", mesh, color, call)?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn resolve_extrude_slices(&mut self, args: &[crate::ast::CallArg], twist_deg: f64) -> usize {
        if let Some(s_val) = self
            .named_arg_value(args, "slices")
            .and_then(|v| v.as_f64())
        {
            if s_val.is_finite() && s_val >= 1.0 {
                let clamped = s_val.round().clamp(
                    1.0,
                    f64::from(u32::try_from(extrude_mesh::MAX_EXTRUDE_SLICES).unwrap_or(256)),
                );
                if let Ok(u) = format!("{clamped:.0}").parse::<usize>() {
                    return u.clamp(1, extrude_mesh::MAX_EXTRUDE_SLICES);
                }
            }
        }
        if twist_deg.abs() <= EXTRUDE_TOL {
            return 1;
        }
        let default_slices = (twist_deg.abs() / 15.0).ceil().clamp(
            4.0,
            f64::from(u32::try_from(extrude_mesh::MAX_EXTRUDE_SLICES).unwrap_or(256)),
        );
        format!("{default_slices:.0}")
            .parse::<usize>()
            .unwrap_or(16)
            .clamp(1, extrude_mesh::MAX_EXTRUDE_SLICES)
    }

    pub(crate) fn try_lower_rotate_extrude(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        depth: usize,
    ) -> Result<Option<Vec<FeatureId>>, CodecError> {
        let angle_deg = match self.named_arg_value(&call.args, "angle") {
            Some(v) => match v.as_f64() {
                Some(a) => a,
                None => return Ok(None),
            },
            None => 360.0,
        };
        if !angle_deg.is_finite() || angle_deg <= EXTRUDE_TOL || angle_deg > 360.0 + EXTRUDE_TOL {
            return Ok(None);
        }
        if let Some(twist) = self.named_arg_value(&call.args, "twist") {
            let Some(t) = twist.as_f64() else {
                return Ok(None);
            };
            if t.abs() > EXTRUDE_TOL {
                return Ok(None);
            }
        }
        let clamped_deg = angle_deg.min(360.0);
        let Some(angle_rad) = Angle::new(clamped_deg.to_radians()) else {
            return Ok(None);
        };
        let Some(plane_frame) = sketch::make_revolve_plane_frame(&xform) else {
            return Ok(None);
        };
        let Some(axis) = sketch::make_revolve_axis(&xform) else {
            return Ok(None);
        };

        let curve_segs =
            extrude_mesh::resolve_segments(&self.env, &call.args, &mut self.eval_budget, 10.0);
        let mut raw_regions = Vec::new();
        if !self.collect_2d_regions_block(
            &call.children,
            Mat4::IDENTITY,
            depth,
            curve_segs,
            &mut raw_regions,
        ) || raw_regions.is_empty()
        {
            return Ok(None);
        }
        let Some(regions) = csg2d::union_regions(raw_regions, curve_segs) else {
            return Ok(None);
        };
        if regions.is_empty()
            || !sketch::regions_are_disjoint(&regions)
            || !sketch::regions_are_positive_x(&regions)
        {
            return Ok(None);
        }

        let Some((picks, _sketch_fid)) = self.emit_sketch_feature(
            Some("rotate_extrude_sketch".to_owned()),
            plane_frame,
            &regions,
        )?
        else {
            return Ok(None);
        };

        let profile = OrderedSelection::named(Anchor::Input, picks).map_err(|err| {
            CodecError::Malformed(format!("invalid rotate_extrude profile selection: {err}"))
        })?;
        let mut opts = NativeOptions::new();
        collect_tessellation_hint_args(&self.env, &call.args, &mut opts);
        add_modifier_options(call, &mut opts);

        checked_inc(&mut self.counts.extrudes, "OpenSCAD extrude counter")?;
        let revolve = FeatureOperation::Revolve(Box::new(Revolve {
            axis: Some(axis),
            span: Some(Span::one_side(Limit::Amount(Dimension::Literal(angle_rad)))),
            native_options: opts,
            ..Revolve::new(
                profile,
                SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }));
        let fid = self.push_feature(Some("rotate_extrude".to_owned()), revolve, None)?;
        Ok(Some(fid.into_iter().collect()))
    }

    fn emit_sketch_feature(
        &mut self,
        name: Option<String>,
        plane_frame: cadmpeg_ir::design::construction::Construction<
            cadmpeg_ir::design::construction::kinds::Frame,
        >,
        regions: &[Region2D],
    ) -> Result<Option<(Vec<Picked>, FeatureId)>, CodecError> {
        if self.next_feature >= MAX_LOWERED_FEATURES {
            self.counts.capped = true;
            return Ok(None);
        }
        let sketch_idx = self.next_sketch;
        let feat_idx = self.next_feature;
        let sketch_id = SketchId::mint(format!("openscad:design:sketch#s{sketch_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid sketch id: {err}")))?;
        let feat_id = FeatureId::mint(format!("openscad:design:feature#f{feat_idx}"))
            .map_err(|err| CodecError::Malformed(format!("invalid feature id: {err}")))?;
        let entity_prefix = format!("openscad:design:sketch-entity#s{sketch_idx}");

        let Some((sketch_rec, entities, pick_targets)) = sketch::build_sketch_records(
            sketch_id.clone(),
            feat_id.clone(),
            None,
            plane_frame,
            regions,
            &entity_prefix,
        ) else {
            return Ok(None);
        };

        checked_inc(&mut self.next_sketch, "OpenSCAD sketch index")?;
        checked_inc(&mut self.next_feature, "OpenSCAD feature index")?;
        self.ir.design.sketches.push(sketch_rec);
        self.ir.design.sketch_entities.extend(entities);
        self.ir.design.features.push(Feature {
            name,
            ..Feature::new(
                feat_id.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id)),
            )
        });
        self.members.push(Member::Feature(feat_id.clone()));
        let picks = pick_targets.into_iter().map(Picked::new).collect();
        Ok(Some((picks, feat_id)))
    }

    fn collect_2d_regions_block(
        &mut self,
        stmts: &[Stmt],
        xform: Mat4,
        depth: usize,
        segs: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        let Some(next_depth) = depth.checked_add(1) else {
            return false;
        };
        if next_depth >= MAX_LOWER_DEPTH {
            return false;
        }
        let saved_env = self.env.clone();
        let mut local_order: Vec<String> = Vec::new();
        let mut local_defs: BTreeMap<String, &Expr> = BTreeMap::new();
        for stmt in stmts {
            if let Stmt::Assign { name, value, .. } = stmt {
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
                Stmt::Assign { .. } | Stmt::ModuleDecl { .. } | Stmt::FunctionDecl { .. } => {}
                _ => {
                    if !self.collect_2d_regions_stmt(stmt, xform, next_depth, segs, out) {
                        ok = false;
                        break;
                    }
                }
            }
        }
        self.env = saved_env;
        ok
    }

    fn collect_2d_regions_stmt(
        &mut self,
        stmt: &Stmt,
        xform: Mat4,
        depth: usize,
        segs: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        if depth >= MAX_LOWER_DEPTH || out.len() >= sketch::MAX_SKETCH_LOOPS {
            return false;
        }
        match stmt {
            Stmt::Block { statements, .. } => {
                self.collect_2d_regions_block(statements, xform, depth, segs, out)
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
                        self.collect_2d_regions_block(body, xform, depth, segs, out)
                    } else if let Some(eb) = else_body {
                        self.collect_2d_regions_block(eb, xform, depth, segs, out)
                    } else {
                        true
                    }
                }
                ControlKind::Let | ControlKind::AssignLegacy => {
                    let saved_env = self.env.clone();
                    for binding in header_args {
                        let Some(name) = &binding.name else {
                            self.env = saved_env;
                            return false;
                        };
                        let Ok(val) = self.env.eval_checked(&binding.value, &mut self.eval_budget)
                        else {
                            self.env = saved_env;
                            return false;
                        };
                        self.env.insert_scoped(name.clone(), val);
                    }
                    let ok = self.collect_2d_regions_block(body, xform, depth, segs, out);
                    self.env = saved_env;
                    ok
                }
                ControlKind::For => {
                    let Some(bindings) = self.eval_for_bindings(header_args) else {
                        return false;
                    };
                    self.collect_2d_for(&bindings, body, xform, depth, segs, out)
                }
                ControlKind::IntersectionFor => {
                    let Some(bindings) = self.eval_for_bindings(header_args) else {
                        return false;
                    };
                    let mut groups: Vec<Vec<Region2D>> = Vec::new();
                    if !self.collect_2d_intersection_for(
                        &bindings,
                        body,
                        xform,
                        depth,
                        segs,
                        &mut groups,
                    ) {
                        return false;
                    }
                    if groups.is_empty() {
                        return true;
                    }
                    let Some(mut acc) = csg2d::union_regions(groups.remove(0), segs) else {
                        return false;
                    };
                    for g in groups {
                        let Some(gu) = csg2d::union_regions(g, segs) else {
                            return false;
                        };
                        let Some(inter) =
                            csg2d::boolean_regions(&acc, &gu, BoolOp2D::Intersection, segs)
                        else {
                            return false;
                        };
                        acc = inter;
                    }
                    out.extend(acc);
                    true
                }
            },
            Stmt::Call(call) => self.collect_2d_regions_call(call, xform, depth, segs, out),
            _ => false,
        }
    }

    fn collect_2d_for(
        &mut self,
        bindings: &[(String, Vec<Value>)],
        body: &[Stmt],
        xform: Mat4,
        depth: usize,
        segs: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
        let Some(((name, items), rest)) = bindings.split_first() else {
            return self.collect_2d_regions_block(body, xform, depth, segs, out);
        };
        let saved_env = self.env.clone();
        for item in items {
            self.env.insert_scoped(name.clone(), item.clone());
            if !self.collect_2d_for(rest, body, xform, depth, segs, out) {
                self.env = saved_env;
                return false;
            }
        }
        self.env = saved_env;
        true
    }

    fn collect_2d_intersection_for(
        &mut self,
        bindings: &[(String, Vec<Value>)],
        body: &[Stmt],
        xform: Mat4,
        depth: usize,
        segs: usize,
        groups: &mut Vec<Vec<Region2D>>,
    ) -> bool {
        let Some(((name, items), rest)) = bindings.split_first() else {
            let mut iter_regs = Vec::new();
            if !self.collect_2d_regions_block(body, xform, depth, segs, &mut iter_regs) {
                return false;
            }
            if !iter_regs.is_empty() {
                groups.push(iter_regs);
            }
            return true;
        };
        let saved_env = self.env.clone();
        for item in items {
            self.env.insert_scoped(name.clone(), item.clone());
            if !self.collect_2d_intersection_for(rest, body, xform, depth, segs, groups) {
                self.env = saved_env;
                return false;
            }
        }
        self.env = saved_env;
        true
    }

    fn collect_2d_regions_call(
        &mut self,
        call: &CallStmt,
        xform: Mat4,
        depth: usize,
        segs: usize,
        out: &mut Vec<Region2D>,
    ) -> bool {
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
            if let Ok(child_count) = u32::try_from(call.children.len()) {
                callee_env.insert_scoped(
                    "$children".to_owned(),
                    Value::Number(f64::from(child_count)),
                );
            }
            let caller_env = std::mem::replace(&mut self.env, callee_env);
            self.child_stack.push(ChildFrame {
                stmts: call.children.clone(),
                env: caller_env.clone(),
            });
            let ok = self.collect_2d_regions_block(&mod_def.body, xform, depth, segs, out);
            self.child_stack.pop();
            self.env = caller_env;
            return ok;
        };

        match builtin {
            BuiltinKind::Group | BuiltinKind::Union | BuiltinKind::Color | BuiltinKind::Render => {
                self.collect_2d_regions_block(&call.children, xform, depth, segs, out)
            }
            BuiltinKind::Echo => {
                self.collect_2d_regions_block(&call.children, xform, depth, segs, out)
            }
            BuiltinKind::Difference => {
                let Some((first, rest)) = call.children.split_first() else {
                    return true;
                };
                let mut target_raw = Vec::new();
                if !self.collect_2d_regions_stmt(first, xform, depth, segs, &mut target_raw) {
                    return false;
                }
                let Some(target) = csg2d::union_regions(target_raw, segs) else {
                    return false;
                };
                let mut tools_raw = Vec::new();
                if !self.collect_2d_regions_block(rest, xform, depth, segs, &mut tools_raw) {
                    return false;
                }
                let Some(tools) = csg2d::union_regions(tools_raw, segs) else {
                    return false;
                };
                let Some(res) = csg2d::boolean_regions(&target, &tools, BoolOp2D::Difference, segs)
                else {
                    return false;
                };
                out.extend(res);
                true
            }
            BuiltinKind::Intersection => {
                let Some((first, rest)) = call.children.split_first() else {
                    return true;
                };
                let mut acc_raw = Vec::new();
                if !self.collect_2d_regions_stmt(first, xform, depth, segs, &mut acc_raw) {
                    return false;
                }
                let Some(mut acc) = csg2d::union_regions(acc_raw, segs) else {
                    return false;
                };
                for child in rest {
                    let mut rhs_raw = Vec::new();
                    if !self.collect_2d_regions_stmt(child, xform, depth, segs, &mut rhs_raw) {
                        return false;
                    }
                    let Some(rhs) = csg2d::union_regions(rhs_raw, segs) else {
                        return false;
                    };
                    let Some(inter) =
                        csg2d::boolean_regions(&acc, &rhs, BoolOp2D::Intersection, segs)
                    else {
                        return false;
                    };
                    acc = inter;
                }
                out.extend(acc);
                true
            }
            BuiltinKind::Hull => {
                let mut child_regs = Vec::new();
                if !self.collect_2d_regions_block(
                    &call.children,
                    xform,
                    depth,
                    segs,
                    &mut child_regs,
                ) {
                    return false;
                }
                let Some(hulled) = csg2d::hull_regions_2d(&child_regs, segs) else {
                    return false;
                };
                out.extend(hulled);
                true
            }
            BuiltinKind::Offset => {
                let mode = if let Some(delta) = self
                    .named_arg_value(&call.args, "delta")
                    .and_then(|v| v.as_f64())
                {
                    let chamfer = self
                        .named_arg_value(&call.args, "chamfer")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    OffsetMode::Delta {
                        amount: delta,
                        chamfer,
                    }
                } else if let Some(r) = self.arg_value(&call.args, "r", 0).and_then(|v| v.as_f64())
                {
                    OffsetMode::Round(r)
                } else {
                    return false;
                };
                let off_segs = extrude_mesh::resolve_segments(
                    &self.env,
                    &call.args,
                    &mut self.eval_budget,
                    mode.amount().abs().max(1.0),
                );
                let mut child_raw = Vec::new();
                if !self.collect_2d_regions_block(
                    &call.children,
                    xform,
                    depth,
                    off_segs.max(DEFAULT_CURVE_SEGMENTS),
                    &mut child_raw,
                ) {
                    return false;
                }
                let Some(child_u) = csg2d::union_regions(child_raw, off_segs) else {
                    return false;
                };
                let Some(res) = csg2d::offset_regions(&child_u, mode, off_segs) else {
                    return false;
                };
                out.extend(res);
                true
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
                if composed.planar_xy_transform().is_none() {
                    return false;
                }
                self.collect_2d_regions_block(&call.children, composed, depth, segs, out)
            }
            BuiltinKind::Square => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let size = self
                    .arg_value(&call.args, "size", 0)
                    .and_then(|v| v.as_vec2_uniform())
                    .unwrap_or([1.0, 1.0]);
                let center = self
                    .arg_value(&call.args, "center", 1)
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let Some(region) = sketch::square_region(size, center, &xy) else {
                    return false;
                };
                out.push(region);
                true
            }
            BuiltinKind::Circle => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let radius = if let Some(d) = self
                    .named_arg_value(&call.args, "d")
                    .and_then(|v| v.as_f64())
                {
                    d * 0.5
                } else {
                    self.arg_value(&call.args, "r", 0)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0)
                };
                let Some(region) = sketch::circle_region(radius, &xy) else {
                    return false;
                };
                out.push(region);
                true
            }
            BuiltinKind::Polygon => {
                let Some(xy) = xform.planar_xy_transform() else {
                    return false;
                };
                let Some(points_val) = self.arg_value(&call.args, "points", 0) else {
                    return false;
                };
                let Some(raw_pts) = points_val.as_vec() else {
                    return false;
                };
                let mut points = Vec::with_capacity(raw_pts.len());
                for pt in raw_pts {
                    let Some(coords) = pt.as_vec2() else {
                        return false;
                    };
                    points.push(coords);
                }
                let paths = if let Some(paths_val) = self.arg_value(&call.args, "paths", 1) {
                    if matches!(paths_val, Value::Undef) {
                        None
                    } else {
                        let Some(raw_paths) = paths_val.as_vec() else {
                            return false;
                        };
                        let mut parsed_paths = Vec::with_capacity(raw_paths.len());
                        for p in raw_paths {
                            let Some(indices) = p.as_vec() else {
                                return false;
                            };
                            let mut idx_vec = Vec::with_capacity(indices.len());
                            for iv in indices {
                                let Some(f) = iv.as_f64() else {
                                    return false;
                                };
                                if f < 0.0 || f.fract() != 0.0 || f > f64::from(u32::MAX) {
                                    return false;
                                }
                                let Ok(u) = format!("{f:.0}").parse::<usize>() else {
                                    return false;
                                };
                                idx_vec.push(u);
                            }
                            parsed_paths.push(idx_vec);
                        }
                        Some(parsed_paths)
                    }
                } else {
                    None
                };
                let Some(regs) = sketch::polygon_regions(&points, paths.as_deref(), &xy) else {
                    return false;
                };
                out.extend(regs);
                true
            }
            BuiltinKind::Children => {
                let Some(frame) = self.child_stack.pop() else {
                    return true;
                };
                let module_env = self.env.clone();
                self.env = frame.env.with_dynamic_from(&module_env);
                let ok = self.collect_2d_regions_block(&frame.stmts, xform, depth, segs, out);
                self.env = module_env;
                self.child_stack.push(frame);
                ok
            }
            _ => false,
        }
    }
}
