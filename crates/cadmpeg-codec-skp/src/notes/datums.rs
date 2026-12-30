// SPDX-License-Identifier: Apache-2.0
//! Conversion of axes, guide lines, guide points, and section planes into
//! CADIR design datums with O(V+E) scope reconciliation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{AxisValue, Construction, PlaneValue};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    Axes, DefIdx, GuideLine, GuidePoint, LayerIdx, SectionPlane, SkpModel, MM_PER_INCH,
};

use super::{
    charge_retained_options, frame_from_z_and_x, frame_from_z_hint, point_mm, set_bool, set_int,
    set_point_mm, set_real, set_text, unit3, MIN_DIR_NORM,
};

const GUIDE_UNBOUNDED_THRESHOLD: f64 = 1.0e20;
const DATUM_BASE_BYTES: u64 = 96;
const MIN_SCOPE_WORK_BUDGET: u64 = 4096;

fn record_guide_layer_and_hidden(
    model: &SkpModel,
    layer_idx: Option<LayerIdx>,
    hidden: bool,
    settings: &mut NativeOptions,
) {
    set_bool(settings, "hidden", hidden);
    if let Some(lidx) = layer_idx {
        if let Some(layer) = model.layers.get(lidx.index()) {
            if let Ok(val) = i64::try_from(layer.entity_id) {
                set_int(settings, "layer_id", val);
            }
            if !layer.name.is_empty() {
                set_text(settings, "layer_name", &layer.name);
            }
        }
    }
}

fn make_datum_feature(
    ctx: &DecodeContext<'_>,
    id: FeatureId,
    name: Option<String>,
    element: DatumElement,
    source_settings: NativeOptions,
    op: &'static str,
) -> Result<Feature, CodecError> {
    let text_bytes = u64_from_index(id.as_str().len())
        .checked_add(name.as_deref().map_or(0, |s| u64_from_index(s.len())))
        .ok_or_else(|| CodecError::Malformed("skp datum size overflow".to_owned()))?;
    charge_retained_options(ctx, DATUM_BASE_BYTES, text_bytes, &source_settings, op)?;
    ctx.charge_entities(1, op)?;
    let mut feature = Feature::new(
        id,
        FeatureDefinition::new(FeatureOperation::Datum(Box::new(Datum {
            source_settings,
            ..Datum::new(element)
        }))),
    );
    feature.name = name;
    Ok(feature)
}

pub(super) fn emit_datums(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let existing_defs: BTreeSet<ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    let mut seen_features = HashSet::<String>::new();
    seen_features
        .try_reserve(ir.design.features.len())
        .map_err(|_| CodecError::Malformed("skp datum feature set allocation failed".into()))?;
    for existing in &ir.design.features {
        seen_features.insert(existing.id.as_str().to_owned());
    }

    let mut native_props_count = 0_u64;
    for (def_ordinal, def) in model.definitions.iter().enumerate() {
        let Some(def_idx) = DefIdx::from_usize(def_ordinal) else {
            break;
        };
        let def_key = ids::definition_key(def_idx, def);
        let def_id = if def_idx == DefIdx::ROOT {
            ids::root_definition_id()
        } else {
            ids::definition_id(def_key)
        };
        if !existing_defs.contains(&def_id) {
            let skipped = def
                .guide_lines
                .len()
                .checked_add(def.guide_points.len())
                .and_then(|n| n.checked_add(def.section_planes.len()))
                .ok_or_else(|| CodecError::Malformed("skp datum count overflow".to_owned()))?;
            if skipped > 0 {
                losses.push(
                    SkpLossCode::GuideUnresolved
                        .note(format!(
                            "{skipped} datum(s) in definition {def_key} skipped because product definition {def_key} was not emitted"
                        ))
                        .with_count(u64_from_index(skipped)),
                );
            }
            continue;
        }
        let mut features = Vec::new();

        if def_idx == DefIdx::ROOT {
            if let Some(axes) = model.axes {
                if let Some(feature) =
                    build_axes_feature(ctx, def_key, axes, &mut seen_features, losses)?
                {
                    features.push(feature);
                }
            }
        }

        for guide in &def.guide_lines {
            if let Some(feature) = build_guide_line_feature(
                ctx,
                model,
                def_key,
                guide,
                &mut seen_features,
                &mut native_props_count,
                losses,
            )? {
                features.push(feature);
            }
        }
        for point in &def.guide_points {
            if let Some(feature) = build_guide_point_feature(
                ctx,
                model,
                def_key,
                point,
                &mut seen_features,
                &mut native_props_count,
                losses,
            )? {
                features.push(feature);
            }
        }
        for section in &def.section_planes {
            if let Some(feature) = build_section_plane_feature(
                ctx,
                model,
                def_key,
                section,
                &mut seen_features,
                &mut native_props_count,
                losses,
            )? {
                features.push(feature);
            }
        }

        if !features.is_empty() {
            let count = features.len();
            if let Some(container_id) = ids::datum_container_id(def_key) {
                ir.add_scope_group(&def_id, container_id, features);
            } else {
                losses.push(
                    SkpLossCode::GuideUnresolved
                        .note(format!(
                            "{count} datum(s) in definition {def_key} skipped because container identity could not be minted"
                        ))
                        .with_count(u64_from_index(count)),
                );
            }
        }
    }
    if native_props_count > 0 {
        losses.push(
            SkpLossCode::GuidePropertiesNative
                .note(format!(
                    "{native_props_count} guide or section plane datum(s) store extra properties (bounds, stipple, origin line, active cut, or symbol) in source_settings"
                ))
                .with_count(native_props_count),
        );
    }
    reconcile_datum_scopes(ctx, ir)?;
    Ok(())
}

/// Incoming scoped ancestor state for one definition in topological order.
#[derive(Clone, PartialEq, Eq)]
enum Claimant {
    None,
    One(usize),
    Multiple,
}

impl Claimant {
    fn merge(&mut self, incoming: usize) {
        *self = match *self {
            Self::None => Self::One(incoming),
            Self::One(existing) if existing == incoming => Self::One(existing),
            Self::One(_) | Self::Multiple => Self::Multiple,
        };
    }
}

/// Ensures every design scope spans a disjoint definition subtree and owns
/// only the unproduced bodies inside that subtree in O(V+E) time.
///
/// Processes definitions in topological order (parents before children) using
/// a single [`WorkBudget`]-bounded Kahn pass, promoting any unscoped node
/// reachable from two distinct scoped ancestors into an `Unstated::Members`
/// boundary scope. Then recomputes `unproduced` across all scopes with one
/// `DesignRecords` pass via [`CadIr::unplaced_bodies_of_scopes`].
fn reconcile_datum_scopes(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    if ir.design.scopes.is_empty() {
        return Ok(());
    }
    let def_count = ir.model.product_definitions.len();
    let occ_count = ir.model.occurrences.len();
    let work_cap = u64_from_index(def_count)
        .checked_add(u64_from_index(occ_count))
        .and_then(|n| n.checked_mul(8))
        .ok_or_else(|| CodecError::Malformed("skp scope work cap overflow".to_owned()))?
        .max(MIN_SCOPE_WORK_BUDGET)
        .min(ctx.policy().limits.max_entities.max(MIN_SCOPE_WORK_BUDGET));
    let budget_limit = usize::try_from(work_cap)
        .map_err(|_| CodecError::Malformed("skp scope work cap exceeds usize".to_owned()))?;
    let budget = WorkBudget::new(budget_limit);

    let mut def_index: HashMap<&str, usize> = HashMap::new();
    def_index
        .try_reserve(def_count)
        .map_err(|_| CodecError::Malformed("skp scope def index alloc".to_owned()))?;
    for (idx, pd) in ir.model.product_definitions.iter().enumerate() {
        def_index.insert(pd.id.as_str(), idx);
    }
    let mut occ_proto: HashMap<&str, usize> = HashMap::new();
    occ_proto
        .try_reserve(occ_count)
        .map_err(|_| CodecError::Malformed("skp scope occ map alloc".to_owned()))?;
    for occ in &ir.model.occurrences {
        if let Some(&proto_idx) = def_index.get(occ.prototype.as_str()) {
            occ_proto.insert(occ.id.as_str(), proto_idx);
        }
    }

    let mut children: Vec<Vec<usize>> = ctx.alloc_filled(def_count, Vec::new(), "skp scope adj")?;
    let mut indegree: Vec<usize> = ctx.alloc_filled(def_count, 0_usize, "skp scope indegree")?;
    for (owner_idx, pd) in ir.model.product_definitions.iter().enumerate() {
        for oid in &pd.occurrences {
            if !budget.charge_by(1) {
                return Err(CodecError::Malformed(
                    "skp scope reconciliation work budget exhausted".to_owned(),
                ));
            }
            if let Some(&child_idx) = occ_proto.get(oid.as_str()) {
                children[owner_idx].push(child_idx);
                indegree[child_idx] = indegree[child_idx]
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("skp scope indegree overflow".into()))?;
            }
        }
    }

    let mut is_scoped: Vec<bool> = ctx.alloc_filled(def_count, false, "skp scope flags")?;
    for scope in &ir.design.scopes {
        if let Some(&idx) = def_index.get(scope.definition.as_str()) {
            is_scoped[idx] = true;
        }
    }

    let mut claimants: Vec<Claimant> =
        ctx.alloc_filled(def_count, Claimant::None, "skp scope claimants")?;
    let mut queue: VecDeque<usize> = VecDeque::new();
    for (idx, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            queue.push_back(idx);
        }
    }

    let mut promoted: Vec<ProductDefinitionId> = Vec::new();
    while let Some(node) = queue.pop_front() {
        if !budget.charge_by(1) {
            return Err(CodecError::Malformed(
                "skp scope reconciliation work budget exhausted".to_owned(),
            ));
        }
        let outgoing = if is_scoped[node] {
            Some(node)
        } else {
            match claimants[node] {
                Claimant::None => None,
                Claimant::One(owner) => Some(owner),
                Claimant::Multiple => {
                    is_scoped[node] = true;
                    promoted.push(ir.model.product_definitions[node].id.clone());
                    Some(node)
                }
            }
        };
        for &child in &children[node] {
            if let Some(owner) = outgoing {
                if !is_scoped[child] {
                    claimants[child].merge(owner);
                }
            }
            if let Some(next) = indegree[child].checked_sub(1) {
                indegree[child] = next;
                if next == 0 {
                    queue.push_back(child);
                }
            }
        }
    }

    for def_id in promoted {
        ir.scope_entry(&def_id).unstated = Some(Unstated::Members);
    }

    // Recompute `unproduced` across every scope in one `DesignRecords` pass.
    for scope in &mut ir.design.scopes {
        scope.unproduced.clear();
    }
    let held: HashSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let unplaced_per_scope: Vec<BTreeSet<cadmpeg_ir::ids::BodyId>> = ir
        .unplaced_bodies_of_scopes()
        .into_iter()
        .map(|set| {
            set.into_iter()
                .filter(|body| held.contains(body.as_str()))
                .cloned()
                .collect()
        })
        .collect();
    for (scope, unproduced) in ir.design.scopes.iter_mut().zip(unplaced_per_scope) {
        scope.unproduced = unproduced;
    }
    Ok(())
}

fn build_axes_feature(
    ctx: &DecodeContext<'_>,
    def_key: u64,
    axes: Axes,
    seen: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Feature>, CodecError> {
    let Some(origin) = point_mm(axes.origin) else {
        losses.push(SkpLossCode::GuideUnresolved.note("model axes origin is non-finite"));
        return Ok(None);
    };
    let (Some(x), Some(y), Some(z)) = (unit3(axes.x), unit3(axes.y), unit3(axes.z)) else {
        losses.push(SkpLossCode::GuideUnresolved.note("model axes contain a degenerate vector"));
        return Ok(None);
    };
    let Some(frame) = frame_from_z_and_x(origin, z, x) else {
        losses.push(SkpLossCode::GuideUnresolved.note("model axes do not form a valid frame"));
        return Ok(None);
    };
    if Vector3::from(frame.y_axis).dot(y) < 0.999 {
        losses
            .push(SkpLossCode::GuideUnresolved.note("model axes are not right-handed orthonormal"));
        return Ok(None);
    }
    if frame.is_identity() {
        return Ok(None);
    }
    let id = ids::datum_feature_id("axes", def_key, 0);
    if !seen.insert(id.as_str().to_owned()) {
        losses.push(SkpLossCode::RecordMalformed.note("duplicate model axes datum skipped"));
        return Ok(None);
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "axes");
    Ok(Some(make_datum_feature(
        ctx,
        id,
        None,
        DatumElement::Frame(Construction::new(Vec::new(), Some(frame))),
        settings,
        "skp model axes datum",
    )?))
}

fn build_guide_line_feature(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    def_key: u64,
    guide: &GuideLine,
    seen: &mut HashSet<String>,
    native_props_count: &mut u64,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Feature>, CodecError> {
    let Some(origin) = point_mm(guide.point) else {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "construction line {} has non-finite origin",
            guide.entity_id
        )));
        return Ok(None);
    };
    let Some(dir) = unit3(guide.direction).and_then(UnitVector3::normalized) else {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "construction line {} has degenerate direction",
            guide.entity_id
        )));
        return Ok(None);
    };
    let id = ids::datum_feature_id("cline", def_key, guide.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        losses.push(SkpLossCode::RecordMalformed.note(format!(
            "duplicate construction line entity id {} skipped",
            guide.entity_id
        )));
        return Ok(None);
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "construction_line");
    let start_bounded =
        guide.start_param.is_finite() && guide.start_param.abs() < GUIDE_UNBOUNDED_THRESHOLD;
    let end_bounded =
        guide.end_param.is_finite() && guide.end_param.abs() < GUIDE_UNBOUNDED_THRESHOLD;
    set_bool(&mut settings, "bounded", start_bounded && end_bounded);
    if start_bounded {
        set_real(&mut settings, "start_mm", guide.start_param * MM_PER_INCH);
    }
    if end_bounded {
        set_real(&mut settings, "end_mm", guide.end_param * MM_PER_INCH);
    }
    if let Some(stipple) = guide.stipple {
        set_int(&mut settings, "stipple", i64::from(stipple));
    }
    record_guide_layer_and_hidden(model, guide.layer, guide.flags.is_hidden(), &mut settings);
    if start_bounded || end_bounded || guide.stipple.is_some() {
        *native_props_count = native_props_count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("skp datum property count overflow".to_owned()))?;
    }
    Ok(Some(make_datum_feature(
        ctx,
        id,
        None,
        DatumElement::Axis(Construction::new(
            Vec::new(),
            Some(AxisValue {
                origin,
                direction: dir,
            }),
        )),
        settings,
        "skp guide line datum",
    )?))
}

fn build_guide_point_feature(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    def_key: u64,
    point: &GuidePoint,
    seen: &mut HashSet<String>,
    native_props_count: &mut u64,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Feature>, CodecError> {
    let Some(pt_mm) = point_mm(point.position) else {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "construction point {} has non-finite position",
            point.entity_id
        )));
        return Ok(None);
    };
    let id = ids::datum_feature_id("cpoint", def_key, point.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        losses.push(SkpLossCode::RecordMalformed.note(format!(
            "duplicate construction point entity id {} skipped",
            point.entity_id
        )));
        return Ok(None);
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "construction_point");
    let has_from = point.from_position.is_some();
    if let Some(from_in) = point.from_position {
        if let Some(from_mm) = point_mm(from_in) {
            let p = from_mm.get();
            set_point_mm(&mut settings, "from_point_mm", [p.x, p.y, p.z]);
        }
    }
    if point.display_as_line {
        set_bool(&mut settings, "display_as_line", true);
    }
    record_guide_layer_and_hidden(model, point.layer, point.flags.is_hidden(), &mut settings);
    if has_from || point.display_as_line {
        *native_props_count = native_props_count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("skp datum property count overflow".to_owned()))?;
    }
    Ok(Some(make_datum_feature(
        ctx,
        id,
        None,
        DatumElement::Points(vec![Construction::new(Vec::new(), Some(pt_mm))]),
        settings,
        "skp guide point datum",
    )?))
}

fn build_section_plane_feature(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    def_key: u64,
    section: &SectionPlane,
    seen: &mut HashSet<String>,
    native_props_count: &mut u64,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Feature>, CodecError> {
    let [nx, ny, nz, offset_d] = section.plane;
    if !(nx.is_finite() && ny.is_finite() && nz.is_finite() && offset_d.is_finite()) {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} has non-finite coefficients",
            section.entity_id
        )));
        return Ok(None);
    }
    let raw_n = Vector3::new(nx, ny, nz);
    let n_len = raw_n.norm();
    if n_len <= MIN_DIR_NORM {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} has degenerate normal",
            section.entity_id
        )));
        return Ok(None);
    }
    let n = raw_n.scale(1.0 / n_len);
    let d_norm = offset_d / n_len;
    let Some(origin) = point_mm([-d_norm * n.x, -d_norm * n.y, -d_norm * n.z]) else {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} origin overflows",
            section.entity_id
        )));
        return Ok(None);
    };
    let Some(frame) = frame_from_z_hint(origin, n) else {
        losses.push(SkpLossCode::GuideUnresolved.note(format!(
            "section plane {} normal does not form a valid frame",
            section.entity_id
        )));
        return Ok(None);
    };
    let id = ids::datum_feature_id("section", def_key, section.entity_id);
    if !seen.insert(id.as_str().to_owned()) {
        losses.push(SkpLossCode::RecordMalformed.note(format!(
            "duplicate section plane entity id {} skipped",
            section.entity_id
        )));
        return Ok(None);
    }
    let mut settings = NativeOptions::new();
    set_text(&mut settings, "kind", "section_plane");
    if let Ok(val) = i64::try_from(section.entity_id) {
        set_int(&mut settings, "entity_id", val);
    }
    set_bool(&mut settings, "active", section.active);
    if let Some(sym) = section.symbol.as_deref().filter(|s| !s.is_empty()) {
        set_text(&mut settings, "symbol", sym);
    }
    record_guide_layer_and_hidden(
        model,
        section.layer,
        section.flags.is_hidden(),
        &mut settings,
    );
    *native_props_count = native_props_count
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("skp datum property count overflow".to_owned()))?;
    let name = section
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(Some(make_datum_feature(
        ctx,
        id,
        name,
        DatumElement::Plane(Construction::new(
            Vec::new(),
            Some(PlaneValue {
                origin,
                normal: frame.z_axis,
                x_axis: frame.x_axis,
            }),
        )),
        settings,
        "skp section plane datum",
    )?))
}
