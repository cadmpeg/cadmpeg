// SPDX-License-Identifier: Apache-2.0
//! Maps a decoded [`FamilyDoc`] into CADIR v11 design scopes, containers,
//! sketches, parameters, configurations, datums, and form features.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, ParameterOverride};
use cadmpeg_ir::design::construction::{AxisValue, Construction, FrameValue, PlaneValue};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, NativeGeometry};
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::design::names::{CodecName, NativeName};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, Sketch, SketchConstraint, SketchEntity, SketchLoop,
    SketchPlane, SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::swept::{
    CornerTransition, Extrude, ExtrudeDirection, Loft, LoftShape, Revolve, Section, Spine, Sweep,
    SweepControls, SweepSection,
};
use cadmpeg_ir::design::options::{
    BlankText, BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, NativeOptions, SolidOutput,
    Targets,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FinitePoint3, FiniteReal, FiniteVector3, IncreasingParameterInterval,
    Length, PositiveLength, UnitVector2, UnitVector3,
};
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::family::geometry::{
    analyze_extrusion, analyze_revolution, analyze_straight_sweep, AnalyticalSolid, FamilyForm,
    FormVisibility, SweepProfileSpec,
};
use crate::family::sketch::{
    assemble_profile_loops, cross3, dot3, norm3, sub3, Curve2, Curve3, FamilyDimKind, PlaneFrame,
    SketchCurveRecord,
};
use crate::family::types::{
    builtin_param_kind, builtin_param_name, FamilyParamDef, FamilyParamSlot, SlotValue,
};
use crate::family::{FamilyDoc, FamilyStats};
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::space;

fn codec_key(name: &'static str) -> CodecName {
    CodecName::new(&cadmpeg_core::codec_id!("rvt"), name)
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("rvt:value"))
}

fn native_text(s: &str) -> Option<NativeOption> {
    if let Some(nb) = NonBlankString::new(s) {
        Some(NativeOption::Text(Dimension::Literal(nb)))
    } else {
        BlankText::new(s.to_owned()).map(NativeOption::Blank)
    }
}

fn insert_count(opts: &mut NativeOptions, key: &'static str, count: usize) {
    if let Ok(val) = i64::try_from(count) {
        opts.insert(
            codec_key(key),
            NativeOption::Integer(Dimension::Literal(val)),
        );
    }
}

fn unread_selection() -> OrderedSelection {
    OrderedSelection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

const REF_PLANE_LEN_TOL_FT: f64 = 1.0e-9;
/// The sine of the angle between the line of a reference plane and its cut
/// vector at or below which the two give no normal.
const REF_PLANE_MIN_SINE: f64 = 1.0e-12;

/// Emits one decoded [`FamilyDoc`] into `ir` and accumulates module statistics.
/// Precomputed model-definition index built once across all embedded families
/// to avoid repeated `O(D + O)` scans inside [`emit_family_doc_indexed`].
pub(super) struct EmitIndex {
    pdef_ids: BTreeSet<cadmpeg_ir::ids::ProductDefinitionId>,
    def_bodies: BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, Vec<cadmpeg_ir::ids::BodyId>>,
    def_children:
        BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, Vec<cadmpeg_ir::ids::ProductDefinitionId>>,
    main_def_ids: Vec<cadmpeg_ir::ids::ProductDefinitionId>,
}

impl EmitIndex {
    pub(super) fn build(ir: &CadIr) -> Self {
        let occ_by_id: BTreeMap<&cadmpeg_ir::ids::OccurrenceId, &Occurrence> =
            ir.model.occurrences.iter().map(|o| (&o.id, o)).collect();
        let mut pdef_ids = BTreeSet::new();
        let mut def_bodies = BTreeMap::new();
        let mut def_children = BTreeMap::new();
        let mut main_def_ids = Vec::new();
        for def in &ir.model.product_definitions {
            pdef_ids.insert(def.id.clone());
            if ids::is_main_doc_definition_id(&def.id) {
                main_def_ids.push(def.id.clone());
            }
            if !def.bodies.is_empty() {
                def_bodies.insert(def.id.clone(), def.bodies.clone());
            }
            let children: Vec<_> = def
                .occurrences
                .iter()
                .filter_map(|oid| occ_by_id.get(oid).map(|o| o.prototype.clone()))
                .collect();
            if !children.is_empty() {
                def_children.insert(def.id.clone(), children);
            }
        }
        Self {
            pdef_ids,
            def_bodies,
            def_children,
            main_def_ids,
        }
    }
}

pub(super) fn emit_family_doc_indexed(
    ctx: &DecodeContext<'_>,
    fdoc: &FamilyDoc,
    is_root_family: bool,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    stats: &mut FamilyStats,
    emit_index: &EmitIndex,
) -> Result<(), CodecError> {
    let scope_id = if is_root_family {
        ids::root_definition_id()
    } else {
        ids::family_definition_id(fdoc.doc, fdoc.owner_family_id())
    };
    let family_label = fdoc.metadata.as_ref().and_then(|m| m.name.clone());
    let family_omniclass = fdoc
        .metadata
        .as_ref()
        .and_then(|m| m.omni_class_code.clone());
    if is_root_family {
        let def_opt = if let Some(existing) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|d| d.id == scope_id)
        {
            Some(existing)
        } else {
            ir.state_root_definition(ctx, scope_id.clone(), ExternalDocument::default())?
        };
        if let Some(def) = def_opt {
            def.kind = Some(ProductDefinitionKind::Part);
            if def.label.is_none() {
                def.label = family_label;
            }
            if let Some(omni) = family_omniclass {
                def.bom_properties
                    .insert(cadmpeg_core::nonblank_const!("omniclass"), omni);
            }
        }
    } else if !emit_index.pdef_ids.contains(&scope_id) {
        let mut def = ProductDefinition::new(scope_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.label = family_label;
        if let Some(omni) = family_omniclass {
            def.bom_properties
                .insert(cadmpeg_core::nonblank_const!("omniclass"), omni);
        }
        ir.model.product_definitions.push(def);
    }

    let Some(container_id) = ids::family_container_id(fdoc.doc, fdoc.owner_family_id()) else {
        losses.push(RvtLossCode::FormUnreadable.note(format!(
            "invalid container identity for family {}",
            fdoc.owner_family_id()
        )));
        return Ok(());
    };
    let mut members: Vec<Member> = Vec::new();
    let mut scope = DesignScope::new(scope_id.clone());

    // Emit parameters and configurations from the owning Family record.
    let mut emitted_param_ids: BTreeSet<i64> = BTreeSet::new();
    let mut used_param_names: BTreeSet<String> = BTreeSet::new();
    let mut param_kinds: BTreeMap<i64, Option<ValueKind>> = BTreeMap::new();
    let mut param_is_expr: BTreeSet<i64> = BTreeSet::new();
    if let Some(meta) = &fdoc.metadata {
        let mut active_config_id = None;
        let current_slots = meta
            .types
            .iter()
            .find(|t| t.is_current)
            .map_or(meta.family_params.as_slice(), |t| t.slots.as_slice());

        // Pre-index parameter kinds across the scope so neutral formula ASTs
        // are emitted only when every operand and root type-checks cleanly.
        for slot in current_slots {
            param_kinds.entry(slot.param_id).or_insert_with(|| {
                fdoc.param_defs
                    .get(&slot.param_id)
                    .and_then(FamilyParamDef::value_kind)
                    .or_else(|| builtin_param_kind(slot.param_id))
            });
        }
        for pdef in fdoc.param_defs.values() {
            param_kinds
                .entry(pdef.id)
                .or_insert_with(|| pdef.value_kind());
        }
        let kind_by_ir_id: BTreeMap<_, _> = param_kinds
            .iter()
            .filter_map(|(&pid, k)| Some((ids::family_parameter_id(fdoc.doc, pid), k.clone()?)))
            .collect();

        for (pos, slot) in current_slots.iter().enumerate() {
            if !emitted_param_ids.insert(slot.param_id) {
                continue;
            }
            let pdef = fdoc.param_defs.get(&slot.param_id);
            let mut has_unknown_fn = false;
            let param = build_design_parameter(
                ParamBuildCtx {
                    fdoc,
                    scope_id: &scope_id,
                    position: u32::try_from(pos).ok(),
                    used_names: &mut used_param_names,
                    kind_by_ir_id: &kind_by_ir_id,
                    has_unknown_fn: &mut has_unknown_fn,
                },
                slot,
                pdef,
            );
            if has_unknown_fn {
                losses.push(RvtLossCode::FormFormulaUnsupported.note(format!(
                    "family parameter {} uses a formula construct without a neutral translation",
                    slot.param_id
                )));
            }
            if slot.is_reporting {
                stats.reporting_params += 1;
            }
            if pdef.is_some_and(|d| d.is_shared) {
                stats.shared_params += 1;
            }
            if slot.formula.is_some() {
                stats.formula_params += 1;
            }
            param_kinds.insert(slot.param_id, param.kind.clone());
            if matches!(param.definition, ParameterDefinition::Expression(_)) {
                param_is_expr.insert(slot.param_id);
            }
            ir.design.parameters.push(param);
            stats.parameters += 1;
        }

        // Also ensure any param defs referenced outside current_slots exist.
        for pdef in fdoc.param_defs.values() {
            if emitted_param_ids.insert(pdef.id) {
                let mut param = DesignParameter::new(
                    ids::family_parameter_id(fdoc.doc, pdef.id),
                    scope_id.clone(),
                    ParameterDefinition::Unset,
                );
                let raw_name = pdef
                    .caption
                    .as_deref()
                    .or_else(|| builtin_param_name(pdef.id));
                param.name = Some(unique_param_name(raw_name, pdef.id, &mut used_param_names));
                let kind = pdef.value_kind();
                param_kinds.insert(pdef.id, kind.clone());
                param.kind = kind;
                ir.design.parameters.push(param);
                stats.parameters += 1;
            }
        }

        for (idx, ty) in meta.types.iter().enumerate() {
            let Ok(idx_u64) = u64::try_from(idx) else {
                continue;
            };
            let cid = ids::family_configuration_id(fdoc.doc, idx_u64, fdoc.owner_family_id());
            if ty.is_current || active_config_id.is_none() {
                active_config_id = Some(cid.clone());
            }
            let mut overrides = Overrides::default();
            for slot in &ty.slots {
                if !param_is_expr.contains(&slot.param_id) {
                    continue;
                }
                let pdef = fdoc.param_defs.get(&slot.param_id);
                let pkind = param_kinds.get(&slot.param_id).and_then(Option::as_ref);
                let mut has_unknown_fn = false;
                let expr = slot.formula.as_ref().map(|ast| {
                    checked_formula_expression(
                        fdoc.doc,
                        ast,
                        pkind,
                        &kind_by_ir_id,
                        &mut has_unknown_fn,
                    )
                });
                let val = slot_to_param_value(fdoc, slot, pdef)
                    .filter(|v| pkind.is_some_and(|k| value_matches_kind(v, k)));
                if expr.is_some() || val.is_some() {
                    overrides.parameters.insert(
                        ids::family_parameter_id(fdoc.doc, slot.param_id),
                        ParameterOverride {
                            expression: expr,
                            value: val,
                            ..ParameterOverride::new()
                        },
                    );
                }
            }
            let cfg = DesignConfiguration {
                name: ty.name.as_deref().and_then(NonBlankString::new),
                position: u32::try_from(idx).ok(),
                comment: if ty.is_current {
                    Some("active family type".to_owned())
                } else {
                    Some("inactive family type; geometry reflects active type".to_owned())
                },
                ..DesignConfiguration::new(cid, scope_id.clone(), overrides)
            };
            ir.design.configurations.push(cfg);
            stats.configurations += 1;
        }
        scope.active_configuration = active_config_id;
    }

    // Group curves by sketch id.
    let mut curves_by_sketch: BTreeMap<u64, Vec<&SketchCurveRecord>> = BTreeMap::new();
    for crv in fdoc.curves.values() {
        if let Some(sid) = crv.sketch_id {
            curves_by_sketch.entry(sid).or_default().push(crv);
        }
    }

    // Emit Reference Planes as Datum features (skip degenerate planes with no
    // resolvable origin/normal/x_axis).
    for rp in fdoc.ref_planes.values() {
        let fid = ids::feature_id(fdoc.doc, rp.id, 0);
        let dir = sub3(rp.free_end, rp.bubble_end);
        let dir_n = norm3(dir);
        let cut_n = norm3(rp.cut_vec);
        let resolved = if dir_n > REF_PLANE_LEN_TOL_FT && cut_n > REF_PLANE_LEN_TOL_FT {
            let x_raw = [dir[0] / dir_n, dir[1] / dir_n, dir[2] / dir_n];
            let c_raw = [
                rp.cut_vec[0] / cut_n,
                rp.cut_vec[1] / cut_n,
                rp.cut_vec[2] / cut_n,
            ];
            let n_raw = cross3(x_raw, c_raw);
            if let (Some(origin), Some(x_axis)) =
                (point3_ft_to_finite(rp.bubble_end), unit_vec3(x_raw))
            {
                x_axis
                    .perpendicular_direction_above(n_raw.into(), REF_PLANE_MIN_SINE)
                    .map(|normal| PlaneValue {
                        origin,
                        normal,
                        x_axis,
                    })
            } else {
                None
            }
        } else {
            None
        };
        let Some(plane_val) = resolved else {
            continue;
        };
        let mut opts = NativeOptions::new();
        opts.insert(
            codec_key("defines_origin"),
            NativeOption::Bool(Dimension::Literal(rp.defines_origin)),
        );
        opts.insert(
            codec_key("defines_wall_closure"),
            NativeOption::Bool(Dimension::Literal(rp.defines_wall_closure)),
        );
        if let Some(code) = rp.ref_name_code {
            opts.insert(
                codec_key("ref_plane_role"),
                NativeOption::Integer(Dimension::Literal(code)),
            );
        }
        let datum = Datum {
            native_options: opts,
            ..Datum::new(DatumElement::Plane(Construction::new(
                Vec::new(),
                Some(plane_val),
            )))
        };
        let feat = Feature {
            name: rp.name.clone(),
            ..Feature::new(
                fid.clone(),
                FeatureDefinition::new(FeatureOperation::Datum(Box::new(datum))),
            )
        };
        ir.design.features.push(feat);
        members.push(Member::Feature(fid));
        stats.ref_planes += 1;
    }

    // Track emitted planar sketches and spatial sketches so form features reference them cleanly.
    let mut emitted_sketches: BTreeMap<u64, (SketchId, Option<PlaneFrame>, Vec<u64>)> =
        BTreeMap::new();
    let mut emitted_spatial: BTreeMap<u64, SpatialSketchId> = BTreeMap::new();

    // Emit planar sketches for every sketch that has curves.
    let mut dropped_curves = 0_usize;
    for (&sid, crvs) in &curves_by_sketch {
        let sk_id = ids::sketch_id(fdoc.doc, sid, 0);
        let sk_feat_id = ids::feature_id(fdoc.doc, sid, 0);
        let plane_id = fdoc
            .var_sketches
            .get(&sid)
            .and_then(|v| v.plane_id)
            .or_else(|| crvs.iter().find_map(|c| c.plane_id));
        let plane_frame = plane_id
            .and_then(|pid| fdoc.sketch_planes.get(&pid))
            .map(|p| p.frame);

        let sketch_plane = match plane_frame.and_then(frame_to_cadir) {
            Some(fv) => SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(fv)))),
            None => SketchPlane::Block,
        };

        let mut entity_ids_by_curve = Vec::new();
        let mut planar_curves = Vec::new();
        let mut nonplanar_curves: Vec<(u64, &Curve3)> = Vec::new();
        let mut all_planar_ok = plane_frame.is_some();
        for (ord, crv) in crvs.iter().enumerate() {
            let ent_id = ids::family_sketch_entity_id(fdoc.doc, crv.id);
            let pcurve = if let Some(frame) = plane_frame {
                match crv.curve.to_plane(&frame) {
                    Ok(c2) => {
                        planar_curves.push((ord, c2.clone()));
                        let mapped = curve2_to_cadir(&c2);
                        if mapped.is_none() {
                            dropped_curves += 1;
                        }
                        mapped
                    }
                    Err(_) => {
                        all_planar_ok = false;
                        nonplanar_curves.push((crv.id, &crv.curve));
                        None
                    }
                }
            } else {
                all_planar_ok = false;
                nonplanar_curves.push((crv.id, &crv.curve));
                None
            };
            let Some(curve_val) = pcurve else {
                continue;
            };
            let mut opts = NativeOptions::new();
            if crv.is_reference_line {
                opts.insert(
                    codec_key("reference_line"),
                    NativeOption::Bool(Dimension::Literal(true)),
                );
            }
            let ent = SketchEntity::<Planar> {
                centerline: crv.is_axis.then_some(true),
                native_options: opts,
                ..SketchEntity::new(
                    ent_id.clone(),
                    sk_id.clone(),
                    EntityDefinition::Free(curve_val),
                )
            };
            ir.design.sketch_entities.push(ent);
            entity_ids_by_curve.push(crv.id);
        }

        if !nonplanar_curves.is_empty() && !fdoc.paths_3d.contains_key(&sid) {
            let sp_id = ids::family_spatial_sketch_id(fdoc.doc, sid);
            let sp_feat_id = ids::feature_id(fdoc.doc, sid, 2);
            let mut emitted_any = false;
            for (crv_id, cv) in nonplanar_curves {
                let Some(sc) = curve3_to_cadir_spatial(cv) else {
                    dropped_curves += 1;
                    continue;
                };
                ir.design
                    .spatial_sketch_entities
                    .push(SketchEntity::<Spatial>::new(
                        ids::family_spatial_sketch_entity_id(fdoc.doc, crv_id, 0),
                        sp_id.clone(),
                        EntityDefinition::Free(sc),
                    ));
                emitted_any = true;
            }
            if emitted_any {
                ir.design.spatial_sketches.push(SpatialSketch::new(
                    sp_id.clone(),
                    sp_feat_id.clone(),
                    SketchSolve::new(EvaluationStatus::Current),
                ));
                ir.design.features.push(Feature::new(
                    sp_feat_id.clone(),
                    FeatureDefinition::new(FeatureOperation::SpatialSketch(sp_id.clone())),
                ));
                members.push(Member::Feature(sp_feat_id));
                stats.spatial_sketches += 1;
            }
        }
        if entity_ids_by_curve.is_empty() {
            continue;
        }

        let mut sk_loops = Vec::new();
        if all_planar_ok && !planar_curves.is_empty() {
            let just_curves: Vec<Curve2> = planar_curves.iter().map(|(_, c)| c.clone()).collect();
            if let Ok(closed) = assemble_profile_loops(&just_curves) {
                for lp in closed {
                    let uses: Vec<BoundaryUse> = lp
                        .members
                        .iter()
                        .filter_map(|&(idx, rev)| {
                            let crv_id = crvs.get(idx)?.id;
                            let ent_id = ids::family_sketch_entity_id(fdoc.doc, crv_id);
                            Some(BoundaryUse {
                                reversed: Some(rev),
                                ..BoundaryUse::new(ent_id)
                            })
                        })
                        .collect();
                    sk_loops.push(SketchLoop::Boundary(uses));
                }
            }
        }

        let mut sk_opts = NativeOptions::new();
        if let Some(vs) = fdoc.var_sketches.get(&sid) {
            if vs.is_host_for_reference_lines {
                sk_opts.insert(
                    codec_key("reference_line_sketch"),
                    NativeOption::Bool(Dimension::Literal(true)),
                );
            }
        }
        let sk = Sketch {
            loops: sk_loops,
            native_options: sk_opts,
            ..Sketch::new(
                sk_id.clone(),
                sk_feat_id.clone(),
                sketch_plane,
                SketchSolve::new(EvaluationStatus::Current),
            )
        };
        ir.design.sketches.push(sk);
        let sk_feat = Feature::new(
            sk_feat_id.clone(),
            FeatureDefinition::new(FeatureOperation::Sketch(sk_id.clone())),
        );
        ir.design.features.push(sk_feat);
        members.push(Member::Feature(sk_feat_id));
        emitted_sketches.insert(sid, (sk_id, plane_frame, entity_ids_by_curve));
        stats.sketches += 1;
    }

    // Emit `Path3d` elements as spatial sketches.
    for path in fdoc.paths_3d.values() {
        let sp_id = ids::family_spatial_sketch_id(fdoc.doc, path.id);
        let sp_feat_id = ids::feature_id(fdoc.doc, path.id, 0);
        for (idx, cv) in path.curves.iter().enumerate() {
            let Some(sc) = curve3_to_cadir_spatial(cv) else {
                dropped_curves += 1;
                continue;
            };
            let Ok(ord_u32) = u32::try_from(idx) else {
                dropped_curves += 1;
                continue;
            };
            let ent = SketchEntity::<Spatial>::new(
                ids::family_spatial_sketch_entity_id(fdoc.doc, path.id, ord_u32),
                sp_id.clone(),
                EntityDefinition::Free(sc),
            );
            ir.design.spatial_sketch_entities.push(ent);
        }
        ir.design.spatial_sketches.push(SpatialSketch::new(
            sp_id.clone(),
            sp_feat_id.clone(),
            SketchSolve::new(EvaluationStatus::Current),
        ));
        ir.design.features.push(Feature::new(
            sp_feat_id.clone(),
            FeatureDefinition::new(FeatureOperation::SpatialSketch(sp_id.clone())),
        ));
        members.push(Member::Feature(sp_feat_id));
        emitted_spatial.insert(path.id, sp_id);
        stats.spatial_sketches += 1;
    }

    // Emit `FamilySymbol.m_arrProfileLoops` for loaded profile families used by sweeps.
    let mut emitted_profile_sketches: BTreeMap<u64, SketchId> = BTreeMap::new();
    for (&sym_id, curves) in &fdoc.profile_symbol_loops {
        if curves.is_empty() {
            continue;
        }
        let sk_id = ids::sketch_id(fdoc.doc, sym_id, 1);
        let sk_feat_id = ids::feature_id(fdoc.doc, sym_id, 1);
        for (idx, cv) in curves.iter().enumerate() {
            let Some(c_plane) = cv
                .to_plane(&PlaneFrame {
                    origin: [0.0, 0.0, 0.0],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 1.0, 0.0],
                    z_axis: [0.0, 0.0, 1.0],
                    raw_z: [0.0, 0.0, 1.0],
                    flip_z: false,
                })
                .ok()
            else {
                dropped_curves += 1;
                continue;
            };
            let Some(pc) = curve2_to_cadir(&c_plane) else {
                dropped_curves += 1;
                continue;
            };
            ir.design.sketch_entities.push(SketchEntity::<Planar>::new(
                ids::family_profile_sketch_entity_id(fdoc.doc, sym_id, idx),
                sk_id.clone(),
                EntityDefinition::Free(pc),
            ));
        }
        ir.design.sketches.push(Sketch::new(
            sk_id.clone(),
            sk_feat_id.clone(),
            SketchPlane::Block,
            SketchSolve::new(EvaluationStatus::Current),
        ));
        ir.design.features.push(Feature::new(
            sk_feat_id.clone(),
            FeatureDefinition::new(FeatureOperation::Sketch(sk_id.clone())),
        ));
        members.push(Member::Feature(sk_feat_id));
        emitted_profile_sketches.insert(sym_id, sk_id);
    }

    if dropped_curves > 0 {
        losses.push(RvtLossCode::CurveUnsupported.note(format!(
            "{dropped_curves} family sketch curve(s) could not be converted to neutral geometry"
        )));
    }

    // Emit sketch dimensions (with parameter labels!) and equality/alignment constraints.
    for dim in &fdoc.dims {
        let Some(sk_id) = dim
            .sketch_id
            .and_then(|sid| emitted_sketches.get(&sid))
            .map(|(id, _, _)| id.clone())
        else {
            continue;
        };
        let mut opts = NativeOptions::new();
        if let Some(label_pid) = dim.segments.iter().find_map(|s| s.label_param_id) {
            opts.insert(
                codec_key("label_param_id"),
                NativeOption::Integer(Dimension::Literal(label_pid)),
            );
            stats.labeled_dims += 1;
        }
        if dim.use_equality_formula {
            opts.insert(
                codec_key("equality"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
        }
        let kind_name = match dim.kind {
            FamilyDimKind::Linear => "linear_dim",
            FamilyDimKind::Radial => "radial_dim",
            FamilyDimKind::Angular => "angular_dim",
        };
        ir.design
            .sketch_constraints
            .push(SketchConstraint::<Planar> {
                native_options: opts,
                ..SketchConstraint::<Planar>::new(
                    ids::family_sketch_constraint_id(fdoc.doc, dim.id, 0),
                    sk_id,
                    SketchRelation::Native {
                        kind: NonBlankString::new(kind_name)
                            .unwrap_or_else(|| cadmpeg_core::nonblank_const!("dim")),
                        operands: Vec::new(),
                        values: Vec::new(),
                    },
                )
            });
        stats.constraints += 1;
    }
    for aln in &fdoc.alignments {
        let Some(sk_id) = aln
            .sketch_id
            .and_then(|sid| emitted_sketches.get(&sid))
            .map(|(id, _, _)| id.clone())
        else {
            continue;
        };
        let mut opts = NativeOptions::new();
        opts.insert(
            codec_key("locked"),
            NativeOption::Bool(Dimension::Literal(aln.is_locked)),
        );
        ir.design
            .sketch_constraints
            .push(SketchConstraint::<Planar> {
                native_options: opts,
                ..SketchConstraint::<Planar>::new(
                    ids::family_sketch_constraint_id(fdoc.doc, aln.id, 1),
                    sk_id,
                    SketchRelation::Native {
                        kind: cadmpeg_core::nonblank_const!("alignment"),
                        operands: Vec::new(),
                        values: Vec::new(),
                    },
                )
            });
        stats.constraints += 1;
    }

    // Emit form features (extrusion, revolution, blend, sweep, swept blend, freeform, text3d).
    for form in &fdoc.forms {
        let fid = ids::feature_id(fdoc.doc, form.id(), 0);
        let output = SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(if form.is_cutting() {
                Boolean::Apply {
                    op: BooleanOp::Cut,
                    targets: Some(Targets::All),
                }
            } else {
                Boolean::NewBody
            }),
            ..SolidOutput::new()
        };

        let op = match form {
            FamilyForm::Extrusion(ext) => {
                stats.extrusions += 1;
                let mut opts = visibility_options(ext.visibility, ext.material_id, &ext.bindings);
                opts.insert(
                    codec_key("always_ref_plane_norm"),
                    NativeOption::Bool(Dimension::Literal(ext.always_ref_plane_norm)),
                );
                let mut reversed = false;
                if let Some(sid) = ext.sketch_id {
                    if let Some(crvs) = curves_by_sketch.get(&sid) {
                        match analyze_extrusion(ext, crvs, &fdoc.sketch_planes) {
                            Ok(solid) => {
                                reversed = solid.reversed_normal;
                                record_analytical(&mut opts, &solid);
                                stats.extrusions_rebuilt += 1;
                                if let Some(&(bb_min, bb_max)) = fdoc.ch103_bboxes.get(&ext.id) {
                                    if solid.bbox_agrees_ft(bb_min, bb_max, 0.05) {
                                        stats.bbox_matches += 1;
                                    } else {
                                        stats.bbox_mismatches += 1;
                                        losses.push(RvtLossCode::FormRebuildMismatch.note(format!(
                                            "rebuilt extrusion {} bounding box differs from saved geometry",
                                            ext.id
                                        )));
                                    }
                                }
                            }
                            Err(reason) => {
                                losses.push(RvtLossCode::FormRebuildSkipped.note(format!(
                                    "extrusion {} analytical rebuild skipped: {reason}",
                                    ext.id
                                )));
                            }
                        }
                    }
                }
                let profile = ext
                    .sketch_id
                    .and_then(|sid| emitted_sketches.get(&sid))
                    .map_or_else(unread_selection, |(sk_id, _, _)| {
                        OrderedSelection::one(
                            Anchor::Input,
                            Picked::new(PickTarget::Sketch(sk_id.clone())),
                        )
                    });
                let span = match (ext.start_ft, ext.end_ft) {
                    (Some(s), Some(e)) => {
                        let ls = Length::new(space::feet_to_mm(s));
                        let le = Length::new(space::feet_to_mm(e));
                        match (ls, le) {
                            (Some(a), Some(b)) => Some(Span::between(
                                Limit::Amount(Dimension::Literal(a)),
                                Limit::Amount(Dimension::Literal(b)),
                            )),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                FeatureOperation::Extrude(Box::new(Extrude {
                    loops: Some(LoopNesting::Alternate),
                    direction: Some(ExtrudeDirection::ProfileNormal {
                        reversed: Some(Dimension::Literal(reversed)),
                    }),
                    span,
                    native_options: opts,
                    ..Extrude::new(profile, output)
                }))
            }
            FamilyForm::Revolution(rev) => {
                stats.revolutions += 1;
                let mut opts = visibility_options(rev.visibility, rev.material_id, &rev.bindings);
                let mut axis_construction = None;
                if let Some(sid) = rev.sketch_id {
                    if let Some(crvs) = curves_by_sketch.get(&sid) {
                        for c in crvs {
                            if c.is_axis {
                                if let Curve3::Line { from, to } = c.curve {
                                    let dir = sub3(to, from);
                                    if let (Some(orig), Some(udir)) =
                                        (point3_ft_to_finite(from), unit_vec3(dir))
                                    {
                                        axis_construction = Some(Construction::new(
                                            Vec::new(),
                                            Some(AxisValue {
                                                origin: orig,
                                                direction: udir,
                                            }),
                                        ));
                                    }
                                }
                            }
                        }
                        match analyze_revolution(rev, crvs) {
                            Ok((solid, old_axis)) => {
                                record_analytical(&mut opts, &solid);
                                if old_axis {
                                    opts.insert(
                                        codec_key("legacy_axis_orientation"),
                                        NativeOption::Bool(Dimension::Literal(true)),
                                    );
                                }
                                stats.revolutions_rebuilt += 1;
                                if let Some(&(bb_min, bb_max)) = fdoc.ch103_bboxes.get(&rev.id) {
                                    if solid.bbox_agrees_ft(bb_min, bb_max, 0.08) {
                                        stats.bbox_matches += 1;
                                    } else {
                                        stats.bbox_mismatches += 1;
                                        losses.push(RvtLossCode::FormRebuildMismatch.note(format!(
                                            "rebuilt revolution {} bounding box differs from saved geometry",
                                            rev.id
                                        )));
                                    }
                                }
                            }
                            Err(reason) => {
                                losses.push(RvtLossCode::FormRebuildSkipped.note(format!(
                                    "revolution {} analytical rebuild skipped: {reason}",
                                    rev.id
                                )));
                            }
                        }
                    }
                }
                let profile = rev
                    .sketch_id
                    .and_then(|sid| emitted_sketches.get(&sid))
                    .map_or_else(unread_selection, |(sk_id, _, _)| {
                        OrderedSelection::one(
                            Anchor::Input,
                            Picked::new(PickTarget::Sketch(sk_id.clone())),
                        )
                    });
                let span = match (rev.start_angle_rad, rev.end_angle_rad) {
                    (Some(s), Some(e)) => match (Angle::new(s), Angle::new(e)) {
                        (Some(a), Some(b)) => Some(Span::between(
                            Limit::Amount(Dimension::Literal(a)),
                            Limit::Amount(Dimension::Literal(b)),
                        )),
                        _ => None,
                    },
                    _ => None,
                };
                FeatureOperation::Revolve(Box::new(Revolve {
                    axis: axis_construction,
                    span,
                    native_options: opts,
                    ..Revolve::new(profile, output)
                }))
            }
            FamilyForm::Blend(bl) => {
                stats.blends += 1;
                let mut opts = visibility_options(bl.visibility, bl.material_id, &bl.bindings);
                if let Some(o0) = bl
                    .first_offset_ft
                    .and_then(|v| Length::new(space::feet_to_mm(v)))
                {
                    opts.insert(
                        codec_key("blend_first_offset"),
                        NativeOption::Length(Dimension::Literal(o0)),
                    );
                }
                if let Some(o1) = bl
                    .second_offset_ft
                    .and_then(|v| Length::new(space::feet_to_mm(v)))
                {
                    opts.insert(
                        codec_key("blend_second_offset"),
                        NativeOption::Length(Dimension::Literal(o1)),
                    );
                }
                if !bl.vertex_pairs.is_empty() {
                    insert_count(&mut opts, "vertex_connection_count", bl.vertex_pairs.len());
                }
                let mut sections = Vec::with_capacity(bl.sketch_ids.len());
                let mut section_losses = Vec::new();
                let mut readable = false;
                for sid in &bl.sketch_ids {
                    let selection = match emitted_sketches.get(sid) {
                        Some((sk_id, _, _)) => {
                            readable = true;
                            OrderedSelection::one(
                                Anchor::Input,
                                Picked::new(PickTarget::Sketch(sk_id.clone())),
                            )
                        }
                        None => {
                            section_losses.push(RvtLossCode::FormUnreadable.note(format!(
                                "Blend element {} references missing sketch {sid}; section kept as unread.",
                                bl.id
                            )));
                            unread_selection()
                        }
                    };
                    sections.push(Section::of(selection));
                }
                if readable {
                    losses.extend(section_losses);
                    FeatureOperation::Loft(Box::new(Loft {
                        sections,
                        native_options: opts,
                        ..Loft::new(LoftShape::new(), output)
                    }))
                } else {
                    losses.push(RvtLossCode::FormUnreadable.note(format!(
                        "Blend element {} has no readable sketch section.",
                        bl.id
                    )));
                    FeatureOperation::unresolved(cadmpeg_ir::design::feature::OperationFamily::Loft)
                }
            }
            FamilyForm::Sweep(sw) => {
                stats.sweeps += 1;
                let mut opts = visibility_options(sw.visibility, sw.material_id, &sw.bindings);
                if sw.is_segmented {
                    opts.insert(
                        codec_key("trajectory_segmented"),
                        NativeOption::Bool(Dimension::Literal(true)),
                    );
                }
                let path_curves: Vec<Curve3> = if let Some(pid) = sw.path_3d_id {
                    fdoc.paths_3d
                        .get(&pid)
                        .map(|p| p.curves.clone())
                        .unwrap_or_default()
                } else if let Some(sid) = sw.path_sketch_id {
                    curves_by_sketch
                        .get(&sid)
                        .map(|v| v.iter().map(|c| c.curve.clone()).collect())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let prof_curves: Vec<Curve3> = match sw.profile.as_ref() {
                    Some(SweepProfileSpec {
                        family_symbol_id: Some(sym),
                        ..
                    }) => fdoc
                        .profile_symbol_loops
                        .get(sym)
                        .cloned()
                        .unwrap_or_default(),
                    Some(SweepProfileSpec {
                        sketch_id: Some(sid),
                        ..
                    }) => curves_by_sketch
                        .get(sid)
                        .map(|v| v.iter().map(|c| c.curve.clone()).collect())
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                if !path_curves.is_empty() && !prof_curves.is_empty() {
                    match analyze_straight_sweep(
                        &path_curves,
                        &prof_curves,
                        sw.profile.as_ref(),
                        &fdoc.profile_ref_planes,
                    ) {
                        Ok(solid) => {
                            record_analytical(&mut opts, &solid);
                            stats.sweeps_rebuilt += 1;
                            if let Some(&(bb_min, bb_max)) = fdoc.ch103_bboxes.get(&sw.id) {
                                if solid.bbox_agrees_ft(bb_min, bb_max, 0.05) {
                                    stats.bbox_matches += 1;
                                } else {
                                    stats.bbox_mismatches += 1;
                                    losses.push(RvtLossCode::FormRebuildMismatch.note(format!(
                                        "rebuilt straight sweep {} bounding box differs from saved geometry",
                                        sw.id
                                    )));
                                }
                            }
                        }
                        Err(reason) => {
                            losses.push(RvtLossCode::FormRebuildSkipped.note(format!(
                                "sweep {} analytical rebuild skipped: {reason}",
                                sw.id
                            )));
                        }
                    }
                }
                let profile_sel = sw
                    .profile
                    .as_ref()
                    .and_then(|p| {
                        p.sketch_id
                            .and_then(|sid| emitted_sketches.get(&sid).map(|(id, _, _)| id.clone()))
                            .or_else(|| {
                                p.family_symbol_id
                                    .and_then(|sym| emitted_profile_sketches.get(&sym).cloned())
                            })
                    })
                    .map_or_else(unread_selection, |sk_id| {
                        OrderedSelection::one(Anchor::Input, Picked::new(PickTarget::Sketch(sk_id)))
                    });
                let path_sel = sw
                    .path_sketch_id
                    .and_then(|sid| {
                        emitted_sketches
                            .get(&sid)
                            .map(|(id, _, _)| Picked::new(PickTarget::Sketch(id.clone())))
                    })
                    .or_else(|| {
                        sw.path_3d_id.and_then(|pid| {
                            let sp_id = emitted_spatial.get(&pid)?.clone();
                            let label = NonBlankString::new(format!("path3d-{pid}"))?;
                            Some(Picked {
                                native: Some(NativeName::text(
                                    cadmpeg_core::codec_id!("rvt"),
                                    label,
                                )),
                                ..Picked::new(PickTarget::Native {
                                    within: Some(NativeOwner::SpatialSketch(sp_id)),
                                })
                            })
                        })
                    })
                    .map_or_else(unread_selection, |picked| {
                        OrderedSelection::one(Anchor::Input, picked)
                    });
                FeatureOperation::Sweep(Box::new(Sweep {
                    transition: Some(CornerTransition::Mitre),
                    native_options: opts,
                    ..Sweep::new(
                        SweepSection::Profile(profile_sel),
                        path_sel,
                        SweepControls::new(),
                        cadmpeg_ir::design::ops::swept::SpineLimits::new(),
                        output,
                    )
                }))
            }
            FamilyForm::SweptBlend(sb) => {
                stats.swept_blends += 1;
                let mut opts = visibility_options(sb.visibility, sb.material_id, &sb.bindings);
                if !sb.vertex_pairs.is_empty() {
                    insert_count(&mut opts, "vertex_connection_count", sb.vertex_pairs.len());
                }
                let mut sections = Vec::with_capacity(sb.profiles.len());
                let mut section_losses = Vec::new();
                let mut readable = false;
                for p in &sb.profiles {
                    let sk = p
                        .sketch_id
                        .and_then(|sid| emitted_sketches.get(&sid).map(|(id, _, _)| id.clone()))
                        .or_else(|| {
                            p.family_symbol_id
                                .and_then(|sym| emitted_profile_sketches.get(&sym).cloned())
                        });
                    let selection = match sk {
                        Some(sk_id) => {
                            readable = true;
                            OrderedSelection::one(
                                Anchor::Input,
                                Picked::new(PickTarget::Sketch(sk_id)),
                            )
                        }
                        None => {
                            section_losses.push(RvtLossCode::FormUnreadable.note(format!(
                                "SweptBlend element {} references a missing profile sketch; section kept as unread.",
                                sb.id
                            )));
                            unread_selection()
                        }
                    };
                    sections.push(Section::of(selection));
                }
                if readable {
                    losses.extend(section_losses);
                    let spine = sb
                        .path_sketch_id
                        .and_then(|sid| emitted_sketches.get(&sid))
                        .map(|(sk_id, _, _)| Spine::Path {
                            path: OrderedSelection::one(
                                Anchor::Input,
                                Picked::new(PickTarget::Sketch(sk_id.clone())),
                            ),
                            controls: Box::new(SweepControls::new()),
                        });
                    FeatureOperation::Loft(Box::new(Loft {
                        sections,
                        spine,
                        native_options: opts,
                        ..Loft::new(LoftShape::new(), output)
                    }))
                } else {
                    losses.push(RvtLossCode::FormUnreadable.note(format!(
                        "SweptBlend element {} has no readable profile section.",
                        sb.id
                    )));
                    FeatureOperation::unresolved(cadmpeg_ir::design::feature::OperationFamily::Loft)
                }
            }
            FamilyForm::FreeForm {
                cutting,
                material_id,
                visibility,
                bindings,
                ..
            } => {
                stats.free_forms += 1;
                let mut opts = visibility_options(*visibility, *material_id, bindings);
                opts.insert(
                    codec_key("cutting"),
                    NativeOption::Bool(Dimension::Literal(*cutting)),
                );
                FeatureOperation::Native {
                    kind: codec_key("free_form"),
                    marker: None,
                    geometry: Some(NativeGeometry::Unread),
                    native_options: opts,
                    source_settings: NativeOptions::new(),
                }
            }
            FamilyForm::Text3d {
                cutting,
                material_id,
                text,
                depth_ft,
                visibility,
                bindings,
                ..
            } => {
                stats.text_3d += 1;
                let mut opts = visibility_options(*visibility, *material_id, bindings);
                opts.insert(
                    codec_key("cutting"),
                    NativeOption::Bool(Dimension::Literal(*cutting)),
                );
                if let Some(txt) = text {
                    if let Some(opt) = native_text(txt.as_str()) {
                        opts.insert(codec_key("text"), opt);
                    }
                }
                if let Some(d) = depth_ft.and_then(|v| Length::new(space::feet_to_mm(v))) {
                    opts.insert(
                        codec_key("depth"),
                        NativeOption::Length(Dimension::Literal(d)),
                    );
                }
                FeatureOperation::Native {
                    kind: codec_key("model_text"),
                    marker: None,
                    geometry: Some(NativeGeometry::Unread),
                    native_options: opts,
                    source_settings: NativeOptions::new(),
                }
            }
        };

        ir.design
            .features
            .push(Feature::new(fid.clone(), FeatureDefinition::new(op)));
        members.push(Member::Feature(fid));
    }

    // Emit Geometry Combinations (`FamilyGeomCombination` / `GeomCombination`) as native cut-graph records.
    for comb in &fdoc.geom_combinations {
        let fid = ids::feature_id(fdoc.doc, comb.id, 0);
        let mut opts = NativeOptions::new();
        let pairs: usize = comb.solid_to_voids.iter().map(|(_, v)| v.len()).sum();
        insert_count(&mut opts, "solid_count", comb.solid_to_voids.len());
        insert_count(&mut opts, "void_cut_pairs", pairs);
        if !comb.always_visible_voids.is_empty() {
            insert_count(
                &mut opts,
                "always_visible_void_count",
                comb.always_visible_voids.len(),
            );
        }
        ir.design.features.push(Feature::new(
            fid.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: codec_key("geom_combination"),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            }),
        ));
        members.push(Member::Feature(fid));
        stats.geom_combinations += 1;
    }

    // Emit MEP connectors as native features preserving domain, size, flow, and parameter bindings.
    for conn in &fdoc.connectors {
        let fid = ids::feature_id(fdoc.doc, conn.id, 0);
        let mut opts = NativeOptions::new();
        if let Some(opt) = native_text(conn.domain.as_str()) {
            opts.insert(codec_key("connector_domain"), opt);
        }
        opts.insert(
            codec_key("connector_primary"),
            NativeOption::Bool(Dimension::Literal(conn.is_primary)),
        );
        if let Some(w) = conn
            .width_ft
            .and_then(|v| Length::new(space::feet_to_mm(v)))
        {
            opts.insert(
                codec_key("width"),
                NativeOption::Length(Dimension::Literal(w)),
            );
        }
        if let Some(h) = conn
            .height_ft
            .and_then(|v| Length::new(space::feet_to_mm(v)))
        {
            opts.insert(
                codec_key("height"),
                NativeOption::Length(Dimension::Literal(h)),
            );
        }
        if let Some(d) = conn
            .diameter_ft
            .and_then(|v| Length::new(space::feet_to_mm(v)))
        {
            opts.insert(
                codec_key("diameter"),
                NativeOption::Length(Dimension::Literal(d)),
            );
        }
        if let Some(sys) = conn.system_type {
            opts.insert(
                codec_key("system_type"),
                NativeOption::Integer(Dimension::Literal(sys)),
            );
        }
        if let Some(ang) = conn.angle_rad.and_then(Angle::new) {
            opts.insert(
                codec_key("connector_angle"),
                NativeOption::Angle(Dimension::Literal(ang)),
            );
        }
        if let Some(pt) = conn.profile_type {
            opts.insert(
                codec_key("profile_type"),
                NativeOption::Integer(Dimension::Literal(pt)),
            );
        }
        if let Some(fc) = conn.flow_config {
            opts.insert(
                codec_key("flow_config"),
                NativeOption::Integer(Dimension::Literal(fc)),
            );
        }
        if let Some(fd) = conn.flow_direction {
            opts.insert(
                codec_key("flow_direction"),
                NativeOption::Integer(Dimension::Literal(fd)),
            );
        }
        if let Some(desc) = &conn.description {
            if let Some(opt) = native_text(desc.as_str()) {
                opts.insert(codec_key("description"), opt);
            }
        }
        if !conn.bindings.is_empty() {
            insert_count(&mut opts, "bound_param_count", conn.bindings.len());
        }
        ir.design.features.push(Feature::new(
            fid.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: codec_key("mep_connector"),
                marker: None,
                geometry: Some(NativeGeometry::None),
                native_options: opts,
                source_settings: NativeOptions::new(),
            }),
        ));
        members.push(Member::Feature(fid));
        stats.connectors += 1;
    }

    // Emit arrays (`LinearArray`, `RadialArray`) preserving count and label parameter.
    for arr in &fdoc.arrays {
        let fid = ids::feature_id(fdoc.doc, arr.id, 0);
        let mut opts = NativeOptions::new();
        opts.insert(
            codec_key("radial"),
            NativeOption::Bool(Dimension::Literal(arr.is_radial)),
        );
        if let Some(c) = arr.count {
            opts.insert(
                codec_key("array_count"),
                NativeOption::Integer(Dimension::Literal(c)),
            );
        }
        if let Some(pid) = arr.count_param_id {
            opts.insert(
                codec_key("count_param_id"),
                NativeOption::Integer(Dimension::Literal(pid)),
            );
        }
        if !arr.member_ids.is_empty() {
            insert_count(&mut opts, "member_count", arr.member_ids.len());
        }
        ir.design.features.push(Feature::new(
            fid.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: codec_key("family_array"),
                marker: None,
                geometry: None,
                native_options: opts,
                source_settings: NativeOptions::new(),
            }),
        ));
        members.push(Member::Feature(fid));
        stats.arrays += 1;
    }

    // Only emit a container/scope when the family has design content.
    // Saved channel-103 bodies belonging to this scope (including bodies on
    // definitions reached through this scope's occurrences) are not linked to
    // specific history features, so list them in `scope.unproduced`.
    {
        let mut visited_defs: BTreeSet<&cadmpeg_ir::ids::ProductDefinitionId> = BTreeSet::new();
        let mut stack: Vec<&cadmpeg_ir::ids::ProductDefinitionId> = vec![&scope_id];
        if is_root_family {
            for id in &emit_index.main_def_ids {
                stack.push(id);
            }
        }
        while let Some(cur_id) = stack.pop() {
            if !visited_defs.insert(cur_id) {
                continue;
            }
            if let Some(bodies) = emit_index.def_bodies.get(cur_id) {
                for bid in bodies {
                    scope.unproduced.insert(bid.clone());
                }
            }
            if let Some(children) = emit_index.def_children.get(cur_id) {
                for child_id in children {
                    stack.push(child_id);
                }
            }
        }
    }
    let has_scope_content = !members.is_empty()
        || !emitted_param_ids.is_empty()
        || scope.active_configuration.is_some();
    if has_scope_content {
        if !members.is_empty() {
            let container = Container::Ordered {
                id: container_id.clone(),
                name: fdoc.metadata.as_ref().and_then(|m| m.name.clone()),
                kind: OrderedKind::Timeline,
                members,
                folders: Vec::new(),
                rollback: None,
                placement: None,
            };
            ir.design.containers.push(container);
            scope.roots.push(container_id);
        }
        ir.design.scopes.push(scope);
    }

    Ok(())
}

fn unique_param_name(
    raw: Option<&str>,
    param_id: i64,
    used: &mut BTreeSet<String>,
) -> NonBlankString {
    let base = raw
        .and_then(NonBlankString::new)
        .map_or_else(|| format!("param_{param_id}"), |s| s.as_str().to_owned());
    if used.insert(base.clone()) {
        if let Some(nb) = NonBlankString::new(&base) {
            return nb;
        }
    }
    let disamb = format!("{base} ({param_id})");
    used.insert(disamb.clone());
    NonBlankString::new(&disamb).unwrap_or_else(|| cadmpeg_core::nonblank_const!("param"))
}

fn value_matches_kind(val: &ParameterValue, kind: &ValueKind) -> bool {
    matches!(
        (val, kind),
        (ParameterValue::Number(_), ValueKind::Quantity(_))
            | (ParameterValue::Integer(_), ValueKind::Integer)
            | (ParameterValue::Boolean(_), ValueKind::Boolean)
            | (ParameterValue::Text(_), ValueKind::Text)
    )
}

fn infer_node_kind(
    node: &cadmpeg_ir::design::expr::Node<cadmpeg_ir::design::dimension::ParameterRef>,
    kind_by_ir_id: &BTreeMap<cadmpeg_ir::design::ids::ParameterId, ValueKind>,
) -> Option<ValueKind> {
    use cadmpeg_ir::design::dimension::RefTarget;
    use cadmpeg_ir::design::expr::{BinaryOp, Function, MulOp, Node, UnaryOp};
    match node {
        Node::Number { unit, .. } => {
            let (_, q) = unit.canonical()?;
            Some(ValueKind::Quantity(q))
        }
        Node::Boolean(_) => Some(ValueKind::Boolean),
        Node::Text(_) => Some(ValueKind::Text),
        Node::Reference(r) => match &r.target {
            RefTarget::Parameter(pid) => kind_by_ir_id.get(pid).cloned(),
            RefTarget::External { .. } => None,
        },
        Node::Unary { op, operand } => {
            let inner = infer_node_kind(operand, kind_by_ir_id)?;
            match (op, &inner) {
                (UnaryOp::Negate, ValueKind::Quantity(_) | ValueKind::Integer) => Some(inner),
                (UnaryOp::Not, ValueKind::Boolean) => Some(ValueKind::Boolean),
                _ => None,
            }
        }
        Node::Sum { first, rest } => {
            let mut acc = infer_node_kind(first, kind_by_ir_id)?;
            if !matches!(acc, ValueKind::Quantity(_) | ValueKind::Integer) {
                return None;
            }
            for (_, rhs) in rest {
                let rk = infer_node_kind(rhs, kind_by_ir_id)?;
                if acc != rk {
                    return None;
                }
                acc = rk;
            }
            Some(acc)
        }
        Node::Product { first, rest } => {
            let mut acc = infer_node_kind(first, kind_by_ir_id)?;
            for (op, rhs) in rest {
                let rk = infer_node_kind(rhs, kind_by_ir_id)?;
                acc = match (op, acc, rk) {
                    (MulOp::Multiply, ValueKind::Quantity(a), ValueKind::Quantity(b)) => {
                        ValueKind::Quantity(a.combined(b, 1)?)
                    }
                    (MulOp::Multiply, ValueKind::Integer, ValueKind::Integer) => ValueKind::Integer,
                    (MulOp::Multiply, ValueKind::Integer, ValueKind::Quantity(a))
                    | (MulOp::Multiply, ValueKind::Quantity(a), ValueKind::Integer) => {
                        ValueKind::Quantity(a)
                    }
                    (MulOp::Divide, ValueKind::Quantity(a), ValueKind::Quantity(b)) => {
                        ValueKind::Quantity(a.combined(b, -1)?)
                    }
                    (MulOp::Divide, ValueKind::Quantity(a), ValueKind::Integer) => {
                        ValueKind::Quantity(a)
                    }
                    _ => return None,
                };
            }
            Some(acc)
        }
        Node::Binary { op, left, right } => {
            let lk = infer_node_kind(left, kind_by_ir_id)?;
            let rk = infer_node_kind(right, kind_by_ir_id)?;
            match op {
                BinaryOp::Power => {
                    if lk == ValueKind::Quantity(Quantity::REAL)
                        && rk == ValueKind::Quantity(Quantity::REAL)
                    {
                        Some(ValueKind::Quantity(Quantity::REAL))
                    } else {
                        None
                    }
                }
                BinaryOp::Equal
                | BinaryOp::NotEqual
                | BinaryOp::Greater
                | BinaryOp::GreaterEqual
                | BinaryOp::Less
                | BinaryOp::LessEqual => (lk == rk).then_some(ValueKind::Boolean),
            }
        }
        Node::All(items) | Node::Any(items) => {
            for item in items {
                if infer_node_kind(item, kind_by_ir_id)? != ValueKind::Boolean {
                    return None;
                }
            }
            Some(ValueKind::Boolean)
        }
        Node::Call { function, args } => match (function, args.as_slice()) {
            (Function::Sin | Function::Cos | Function::Tan, [a]) => {
                let ak = infer_node_kind(a, kind_by_ir_id)?;
                (ak == ValueKind::Quantity(Quantity::ANGLE))
                    .then_some(ValueKind::Quantity(Quantity::REAL))
            }
            (Function::Abs, [a]) => {
                let ak = infer_node_kind(a, kind_by_ir_id)?;
                matches!(ak, ValueKind::Quantity(_) | ValueKind::Integer).then_some(ak)
            }
            (Function::Sqrt, [a]) => {
                let ak = infer_node_kind(a, kind_by_ir_id)?;
                (ak == ValueKind::Quantity(Quantity::REAL))
                    .then_some(ValueKind::Quantity(Quantity::REAL))
            }
            _ => None,
        },
        Node::If { cases, otherwise } => {
            let mut result_kind = infer_node_kind(otherwise, kind_by_ir_id)?;
            for (cond, val) in cases {
                if infer_node_kind(cond, kind_by_ir_id)? != ValueKind::Boolean {
                    return None;
                }
                let vk = infer_node_kind(val, kind_by_ir_id)?;
                if vk != result_kind {
                    return None;
                }
                result_kind = vk;
            }
            Some(result_kind)
        }
        _ => None,
    }
}

fn checked_formula_expression(
    doc: DocKey,
    ast: &crate::family::types::FormulaAst,
    pkind: Option<&ValueKind>,
    kind_by_ir_id: &BTreeMap<cadmpeg_ir::design::ids::ParameterId, ValueKind>,
    has_unknown_fn: &mut bool,
) -> cadmpeg_ir::design::expr::Expression {
    use cadmpeg_ir::design::expr::{Expression, ExpressionDialect};
    let expr = ast.to_cadir_expression(doc, has_unknown_fn);
    let Some(expected) = pkind else {
        return Expression::source(
            ExpressionDialect::Native(cadmpeg_core::nonblank_const!("rvt")),
            &ast.to_source_text(),
            Vec::new(),
            Vec::new(),
        );
    };
    if let Expression::Neutral(ref neutral) = expr {
        if infer_node_kind(&neutral.0, kind_by_ir_id).as_ref() != Some(expected) {
            return Expression::source(
                ExpressionDialect::Native(cadmpeg_core::nonblank_const!("rvt")),
                &ast.to_source_text(),
                Vec::new(),
                Vec::new(),
            );
        }
    }
    expr
}

struct ParamBuildCtx<'a> {
    fdoc: &'a FamilyDoc,
    scope_id: &'a cadmpeg_ir::ids::ProductDefinitionId,
    position: Option<u32>,
    used_names: &'a mut BTreeSet<String>,
    kind_by_ir_id: &'a BTreeMap<cadmpeg_ir::design::ids::ParameterId, ValueKind>,
    has_unknown_fn: &'a mut bool,
}

fn build_design_parameter(
    bctx: ParamBuildCtx<'_>,
    slot: &FamilyParamSlot,
    pdef: Option<&FamilyParamDef>,
) -> DesignParameter {
    let ParamBuildCtx {
        fdoc,
        scope_id,
        position,
        used_names,
        kind_by_ir_id,
        has_unknown_fn,
    } = bctx;
    let pid = ids::family_parameter_id(fdoc.doc, slot.param_id);
    let raw_name = pdef
        .and_then(|d| d.caption.as_deref())
        .or_else(|| builtin_param_name(slot.param_id));
    let name = Some(unique_param_name(raw_name, slot.param_id, used_names));
    let kind = pdef
        .and_then(FamilyParamDef::value_kind)
        .or_else(|| builtin_param_kind(slot.param_id));
    let unit = match &kind {
        Some(ValueKind::Quantity(Quantity::LENGTH)) => Some(Unit::from(UnitSymbol::Mm)),
        Some(ValueKind::Quantity(Quantity::ANGLE)) => Some(Unit::from(UnitSymbol::Rad)),
        Some(ValueKind::Quantity(Quantity::AREA)) => std::num::NonZeroI8::new(2).map(|power| {
            Unit(vec![cadmpeg_ir::design::units::UnitFactor {
                symbol: UnitSymbol::Mm,
                power,
            }])
        }),
        _ => None,
    };
    let mut value = slot_to_param_value(fdoc, slot, pdef)
        .filter(|v| kind.as_ref().is_some_and(|k| value_matches_kind(v, k)));
    let definition = if slot.is_reporting {
        // Revit reporting parameters are driven by a dimension in another
        // element record without a neutral sketch constraint binding.
        ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::source(
            cadmpeg_ir::design::expr::ExpressionDialect::Native(cadmpeg_core::nonblank_const!(
                "rvt"
            )),
            "reporting parameter",
            Vec::new(),
            Vec::new(),
        ))
    } else if let Some(ast) = &slot.formula {
        if kind.is_none() {
            value = None;
        }
        ParameterDefinition::Expression(checked_formula_expression(
            fdoc.doc,
            ast,
            kind.as_ref(),
            kind_by_ir_id,
            has_unknown_fn,
        ))
    } else if kind.is_none() {
        value = None;
        ParameterDefinition::Unset
    } else {
        let lit_node = match &value {
            Some(ParameterValue::Number(v)) => {
                cadmpeg_ir::design::expr::Node::literal(v.get(), unit.clone().unwrap_or_default())
            }
            Some(ParameterValue::Integer(i)) => i32::try_from(*i).ok().and_then(|v| {
                cadmpeg_ir::design::expr::Node::literal(f64::from(v), Unit::default())
            }),
            Some(ParameterValue::Boolean(b)) => Some(cadmpeg_ir::design::expr::Node::Boolean(*b)),
            Some(ParameterValue::Text(t)) => Some(cadmpeg_ir::design::expr::Node::Text(t.clone())),
            None => None,
        };
        match lit_node {
            Some(node) => {
                ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Neutral(
                    cadmpeg_ir::design::expr::Neutral(node),
                ))
            }
            None => {
                value = None;
                ParameterDefinition::Unset
            }
        }
    };
    let mut native_options = NativeOptions::new();
    if slot.is_reporting {
        native_options.insert(
            codec_key("reporting"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    if slot.is_instance || pdef.is_some_and(|d| d.is_instance) {
        native_options.insert(
            codec_key("instance_parameter"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    if let Some(d) = pdef {
        if d.is_shared {
            native_options.insert(
                codec_key("shared_parameter"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
        }
        if let Some(guid) = d.shared_guid {
            if let Some(opt) = native_text(&crate::value::format_guid(guid)) {
                native_options.insert(codec_key("shared_guid"), opt);
            }
        }
    }
    DesignParameter {
        position,
        name,
        kind,
        unit,
        value,
        native_options,
        ..DesignParameter::new(pid, scope_id.clone(), definition)
    }
}

fn slot_to_param_value(
    fdoc: &FamilyDoc,
    slot: &FamilyParamSlot,
    pdef: Option<&FamilyParamDef>,
) -> Option<ParameterValue> {
    match slot.resolved_value(pdef) {
        SlotValue::Double(_) => slot.canonical_number(pdef).map(ParameterValue::Number),
        SlotValue::Integer(i) => Some(ParameterValue::Integer(i)),
        SlotValue::Boolean(b) => Some(ParameterValue::Boolean(b)),
        SlotValue::Text(s) => Some(ParameterValue::Text(s)),
        SlotValue::ElementId(eid) => {
            if eid == -1 {
                return None;
            }
            if let Ok(uid) = u64::try_from(eid) {
                if let Some(label) = fdoc.element_labels.get(&uid) {
                    return Some(ParameterValue::Text(label.clone()));
                }
            }
            Some(ParameterValue::Text(format!("elem:{eid}")))
        }
        SlotValue::Unresolved => None,
    }
}

fn visibility_options(
    vis: FormVisibility,
    material_id: Option<i64>,
    bindings: &[crate::family::geometry::ParamBinding],
) -> NativeOptions {
    let mut opts = NativeOptions::new();
    if let Some(raw) = vis.raw_flags {
        opts.insert(
            codec_key("visibility_flags"),
            NativeOption::Integer(Dimension::Literal(i64::from(raw))),
        );
    }
    opts.insert(
        codec_key("detail_coarse"),
        NativeOption::Bool(Dimension::Literal(vis.detail_coarse)),
    );
    opts.insert(
        codec_key("detail_medium"),
        NativeOption::Bool(Dimension::Literal(vis.detail_medium)),
    );
    opts.insert(
        codec_key("detail_fine"),
        NativeOption::Bool(Dimension::Literal(vis.detail_fine)),
    );
    if let Some(v) = vis.stored_visible {
        opts.insert(
            codec_key("visible"),
            NativeOption::Bool(Dimension::Literal(v)),
        );
    }
    if let Some(pid) = vis.visible_param_id {
        opts.insert(
            codec_key("visible_param_id"),
            NativeOption::Integer(Dimension::Literal(pid)),
        );
    }
    if let Some(mid) = material_id {
        opts.insert(
            codec_key("material_id"),
            NativeOption::Integer(Dimension::Literal(mid)),
        );
    }
    if !bindings.is_empty() {
        insert_count(&mut opts, "bound_param_count", bindings.len());
    }
    opts
}

fn record_analytical(opts: &mut NativeOptions, solid: &AnalyticalSolid) {
    if let Some(vol) = FiniteReal::new(solid.volume_mm3) {
        opts.insert(
            codec_key("analytical_volume_mm3"),
            NativeOption::Real(Dimension::Literal(vol)),
        );
    }
    if let Some(pmin) = point3_ft_to_finite(solid.bbox_min_ft) {
        opts.insert(codec_key("analytical_bbox_min"), NativeOption::Point(pmin));
    }
    if let Some(pmax) = point3_ft_to_finite(solid.bbox_max_ft) {
        opts.insert(codec_key("analytical_bbox_max"), NativeOption::Point(pmax));
    }
}

fn curve2_to_cadir(c: &Curve2) -> Option<PlanarCurve> {
    match c {
        Curve2::Line { from, to } => Some(PlanarCurve::Line {
            start: point2_ft_to_finite(*from)?,
            end: point2_ft_to_finite(*to)?,
        }),
        Curve2::Arc {
            center,
            x_axis,
            y_axis,
            radius,
            start,
            end,
            is_full_circle,
        } => {
            let ctr = point2_ft_to_finite(*center)?;
            let rad = PositiveLength::new(space::feet_to_mm(*radius))?;
            if *is_full_circle {
                Some(PlanarCurve::Circle {
                    center: ctr,
                    radius: rad,
                })
            } else {
                let base_angle = libm::atan2(x_axis[1], x_axis[0]);
                let turn = x_axis[0] * y_axis[1] - x_axis[1] * y_axis[0];
                let (a0, a1) = if turn >= 0.0 {
                    (base_angle + start, base_angle + end)
                } else {
                    (base_angle - end, base_angle - start)
                };
                Some(PlanarCurve::Arc {
                    center: ctr,
                    radius: rad,
                    start: Angle::new(a0)?,
                    end: Angle::new(a1)?,
                })
            }
        }
        Curve2::Ellipse {
            center,
            x_axis,
            x_len,
            y_len,
            start,
            end,
            is_full_ellipse,
            ..
        } => {
            let ctr = point2_ft_to_finite(*center)?;
            let (major_vec, r_maj, r_min, range) = if *x_len >= *y_len {
                (
                    *x_axis,
                    *x_len,
                    *y_len,
                    (!is_full_ellipse).then_some([*start, *end]),
                )
            } else {
                let perp = [-x_axis[1], x_axis[0]];
                (
                    perp,
                    *y_len,
                    *x_len,
                    (!is_full_ellipse).then_some([
                        *start - std::f64::consts::FRAC_PI_2,
                        *end - std::f64::consts::FRAC_PI_2,
                    ]),
                )
            };
            let major = UnitVector2::new([major_vec[0], major_vec[1]])?;
            let radii = [
                PositiveLength::new(space::feet_to_mm(r_maj))?,
                PositiveLength::new(space::feet_to_mm(r_min))?,
            ];
            let range = match range {
                Some([a, b]) => Some([Angle::new(a)?, Angle::new(b)?]),
                None => None,
            };
            Some(PlanarCurve::Ellipse {
                center: ctr,
                major,
                radii,
                range,
            })
        }
    }
}

fn curve3_to_cadir_spatial(c: &Curve3) -> Option<SpatialCurve> {
    match c {
        Curve3::Line { from, to } => {
            let p0 = point3_ft_to_finite(*from)?;
            let p1 = point3_ft_to_finite(*to)?;
            let delta = p1.get().vector_from(p0.get());
            let dir = UnitVector3::normalized_nonzero(FiniteVector3::new(delta)?)?;
            let range = IncreasingParameterInterval::new([0.0, delta.norm()])?;
            Some(SpatialCurve::Bounded(
                cadmpeg_ir::design::ops::sketch::BoundedCurve {
                    range: Some(range),
                    ..cadmpeg_ir::design::ops::sketch::BoundedCurve::new(InlineCurve::Line(
                        LineCurve::new(p0, dir),
                    ))
                },
            ))
        }
        Curve3::NurbsSpline {
            degree,
            closed,
            rational,
            control_points,
            knots,
        } => {
            if *degree == 0
                || control_points.len() <= usize::try_from(*degree).ok()?
                || knots.is_empty()
            {
                return None;
            }
            let poles: Vec<Point3> = control_points
                .iter()
                .map(|(p, _)| space::point_ft_to_mm(*p))
                .collect();
            let weights = rational.then(|| control_points.iter().map(|(_, w)| *w).collect());
            let nurbs =
                NurbsCurve::from_lanes(*degree, knots.clone(), poles, weights, *closed).ok()?;
            Some(SpatialCurve::Bounded(
                cadmpeg_ir::design::ops::sketch::BoundedCurve::new(InlineCurve::Nurbs(nurbs)),
            ))
        }
        Curve3::Arc {
            center,
            x_axis,
            y_axis,
            radius,
            start,
            end,
            is_full_circle,
        } => {
            let axis = cross3(*x_axis, *y_axis);
            let axis_dir = space::unit_dir(axis)?;
            let x_dir = space::unit_dir(*x_axis)?;
            let rad_mm = space::feet_to_mm(*radius);
            let circle =
                CircleCurve::try_new(space::point_ft_to_mm(*center), axis_dir, x_dir, rad_mm)
                    .ok()?;
            let range = if *is_full_circle {
                None
            } else {
                IncreasingParameterInterval::new([*start, *end])
            };
            Some(SpatialCurve::Bounded(
                cadmpeg_ir::design::ops::sketch::BoundedCurve {
                    range,
                    ..cadmpeg_ir::design::ops::sketch::BoundedCurve::new(InlineCurve::Circle(
                        circle,
                    ))
                },
            ))
        }
        Curve3::Ellipse {
            center,
            x_axis,
            y_axis,
            x_len,
            y_len,
            start,
            end,
            is_full_ellipse,
        } => {
            let axis = cross3(*x_axis, *y_axis);
            let axis_dir = space::unit_dir(axis)?;
            let (maj_raw, r_maj, r_min, range_raw) = if *x_len >= *y_len {
                (
                    *x_axis,
                    *x_len,
                    *y_len,
                    (!is_full_ellipse).then_some([*start, *end]),
                )
            } else {
                (
                    *y_axis,
                    *y_len,
                    *x_len,
                    (!is_full_ellipse).then_some([
                        *start - std::f64::consts::FRAC_PI_2,
                        *end - std::f64::consts::FRAC_PI_2,
                    ]),
                )
            };
            let maj_dir = space::unit_dir(maj_raw)?;
            let ellipse = EllipseCurve::try_new(
                space::point_ft_to_mm(*center),
                axis_dir,
                maj_dir,
                space::feet_to_mm(r_maj),
                space::feet_to_mm(r_min),
            )
            .ok()?;
            let range = range_raw.and_then(|[a, b]| IncreasingParameterInterval::new([a, b]));
            Some(SpatialCurve::Bounded(
                cadmpeg_ir::design::ops::sketch::BoundedCurve {
                    range,
                    ..cadmpeg_ir::design::ops::sketch::BoundedCurve::new(InlineCurve::Ellipse(
                        ellipse,
                    ))
                },
            ))
        }
        Curve3::HermiteSpline {
            points,
            tangents,
            params,
        } => {
            let (&t0, &t1) = (params.first()?, params.last()?);
            let nurbs =
                crate::geometry::curves::hermite_1d_to_nurbs_mm(params, points, tangents, [t0, t1])
                    .ok()?;
            Some(SpatialCurve::Bounded(
                cadmpeg_ir::design::ops::sketch::BoundedCurve::new(InlineCurve::Nurbs(nurbs)),
            ))
        }
    }
}

fn frame_to_cadir(frame: PlaneFrame) -> Option<FrameValue> {
    let origin = point3_ft_to_finite(frame.origin)?;
    let x_dir = space::unit_dir(frame.x_axis)?;
    let z_raw = cross3(frame.x_axis, frame.y_axis);
    let z_dir = space::unit_dir(z_raw)?;
    let y_raw = cross3([z_dir.x, z_dir.y, z_dir.z], [x_dir.x, x_dir.y, x_dir.z]);
    let y_dir = space::unit_dir(y_raw)?;
    Some(FrameValue {
        origin,
        x_axis: UnitVector3::normalized_nonzero(FiniteVector3::new(x_dir)?)?,
        y_axis: UnitVector3::normalized_nonzero(FiniteVector3::new(y_dir)?)?,
        z_axis: UnitVector3::normalized_nonzero(FiniteVector3::new(z_dir)?)?,
    })
}

fn point2_ft_to_finite(p: [f64; 2]) -> Option<FinitePoint2> {
    FinitePoint2::new(cadmpeg_ir::math::Point2::from([
        space::feet_to_mm(p[0]),
        space::feet_to_mm(p[1]),
    ]))
}

fn point3_ft_to_finite(p: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(space::point_ft_to_mm(p))
}

fn unit_vec3(v: [f64; 3]) -> Option<UnitVector3> {
    let dir = space::unit_dir(v)?;
    UnitVector3::normalized_nonzero(FiniteVector3::new(dir)?)
}
