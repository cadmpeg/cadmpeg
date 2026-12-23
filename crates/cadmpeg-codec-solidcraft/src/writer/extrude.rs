// SPDX-License-Identifier: Apache-2.0
//! Lower sketch extrusions.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeDirection, ExtrudeOrigin, HoleDraft,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, ProfileRef, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, SketchRegion};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;
use std::collections::BTreeMap;

use super::lower::Lineage;

const ORIGIN_PLANE_PARALLEL_TOLERANCE: f64 = 1e-6;
const ORIGIN_PLANE_OFFSET_TOLERANCE: f64 = 1e-9;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft extrude {message}"))
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    feature: &cadmpeg_ir::design::feature::Feature,
    configuration: Option<&cadmpeg_ir::design::ids::ConfigurationId>,
    extrude: &Extrude,
    id: u64,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let name = feature.name.as_deref().unwrap_or("Extrude");
    if extrude.fit.is_some() || extrude.outside.is_some() || extrude.sheet_cut.is_some() {
        return Err(refuse("has unsupported options"));
    }
    if !matches!(extrude.output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("has a non-solid output"));
    }
    let (sketch, sketch_id, profiles) = profile(ir, lineage, &extrude.profile, extrude.loops)?;
    let operation = operation(extrude.output.boolean.as_ref())?;
    let reversed = match &extrude.direction {
        None
        | Some(ExtrudeDirection::ProfileNormal {
            reversed: None | Some(Dimension::Literal(false)),
        }) => false,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        }) => true,
        _ => return Err(refuse("has an unsupported direction")),
    };
    let mut extent = json!({"direction": if reversed { "negative" } else { "positive" }});
    let dim = |d| {
        super::expr::dimension(
            Some(d),
            &lineage.parameters,
            cadmpeg_ir::scalar::Length::get,
            " mm",
        )
    };
    match &extrude.span {
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::Amount(_)) => {
            let Limit::Amount(second) = start.as_ref() else {
                return Err(refuse("has an unsupported start limit"));
            };
            let Limit::Amount(first) = end.as_ref() else {
                return Err(refuse("has an unsupported end limit"));
            };
            extent["distance"] = json!(dim(first)?);
            extent["distance2"] = json!(dim(second)?);
        }
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::AtOrigin) => {
            match end.as_ref() {
                Limit::Amount(value) => extent["distance"] = json!(dim(value)?),
                Limit::ThroughAll => {
                    extent["distance"] = json!("1 mm");
                    extent["through_all"] = json!(true);
                }
                _ => return Err(refuse("has an unsupported end limit")),
            }
        }
        Some(Span::Symmetric {
            amount: Some(value),
            measure,
            limit: None,
        }) if !reversed => {
            let resolved = (*measure).or_else(|| {
                ir.resolve_symmetric_extrude_measure(
                    &feature.id,
                    configuration,
                    &cadmpeg_core::decode::ResourceLimits::desktop(),
                )
            });
            let Some(measure) = resolved else {
                return Err(refuse("has an unsupported span"));
            };
            extent["distance"] = json!(dim(value)?);
            extent["direction"] = json!("symmetric");
            extent["convention"] = json!(match measure {
                SymmetricMeasure::Total => "total_distance",
                SymmetricMeasure::PerSide => "legacy_per_side",
            });
        }
        _ => return Err(refuse("has an unsupported span")),
    }
    match &extrude.origin {
        None | Some(ExtrudeOrigin::ProfilePlane) => {}
        Some(ExtrudeOrigin::Offset(value)) => {
            let value = dim(value)?;
            extent["start_offset"] = json!(if reversed {
                format!("-({value})")
            } else {
                value
            });
        }
        Some(ExtrudeOrigin::Plane(plane)) => {
            let plane = plane
                .resolved
                .as_ref()
                .ok_or_else(|| refuse("has an unresolved origin plane"))?;
            let (origin, normal) = lineage
                .sketch_frames
                .get(&sketch.id)
                .ok_or_else(|| refuse("sketch frame is missing"))?;
            let plane_normal = cadmpeg_ir::math::Vector3::from(plane.normal);
            let alignment = plane_normal.x * normal[0]
                + plane_normal.y * normal[1]
                + plane_normal.z * normal[2];
            if (alignment.abs() - 1.0).abs() > ORIGIN_PLANE_PARALLEL_TOLERANCE {
                return Err(refuse("has a non-parallel origin plane"));
            }
            let point = plane.origin.get();
            let offset = (point.x - origin[0]) * normal[0]
                + (point.y - origin[1]) * normal[1]
                + (point.z - origin[2]) * normal[2];
            if offset.abs() > ORIGIN_PLANE_OFFSET_TOLERANCE {
                extent["start_offset"] = json!(format!("{offset} mm"));
            }
        }
        _ => return Err(refuse("has an unsupported origin")),
    }
    if let Some(draft) = &extrude.draft {
        if !matches!(draft.neutral, None | Some(DraftNeutral::Origin))
            || !matches!(draft.holes, None | Some(HoleDraft::WithRegion))
            || (draft.start.is_some() && extent.get("distance2").is_none())
            || (draft.end.is_some() && draft.start.is_none() && extent.get("distance2").is_some())
        {
            return Err(refuse("has unsupported draft options"));
        }
        let angle = |value| {
            super::expr::dimension(
                Some(value),
                &lineage.parameters,
                cadmpeg_ir::scalar::Angle::get,
                " rad",
            )
            .map(|value| format!("-({value})"))
        };
        if let Some(value) = &draft.end {
            extent["taper"] = json!(angle(value)?);
        }
        if let Some(value) = &draft.start {
            extent["taper2"] = json!(angle(value)?);
        }
    }
    let mut result = json!({"id": id, "name": name, "suppressed": suppressed, "type": "extrude", "sketch": sketch_id, "profiles": profiles, "extent": extent, "operation": operation});
    set_targets(&mut result, lineage, extrude.output.boolean.as_ref())?;
    Ok(result)
}

fn is_single_closed_non_analytic_sketch(
    ir: &CadIr,
    sketch: &cadmpeg_ir::design::ids::SketchId,
) -> bool {
    let mut drawn = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            entity.sketch == *sketch
                && entity.construction != Some(true)
                && entity.centerline != Some(true)
        })
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => Some(curve),
            EntityDefinition::Defined { solved, .. } => solved.as_ref(),
        })
        .filter(|curve| !matches!(curve, Some(PlanarCurve::Point(_))));
    let Some(Some(only)) = drawn.next() else {
        return false;
    };
    if drawn.next().is_some() {
        return false;
    }
    matches!(
        only,
        PlanarCurve::Ellipse { range: None, .. } | PlanarCurve::Nurbs(_)
    )
}

fn sole_curve(region: &SketchRegion) -> Option<&SketchEntityId> {
    let ([usage], []) = (region.outer.as_slice(), region.holes.as_slice()) else {
        return None;
    };
    usage.fragment.is_none().then_some(&usage.entity)
}

fn picked_ellipse<'a>(
    ir: &CadIr,
    sketch: &Sketch,
    map: &'a super::sketch::SketchEntityMap,
    pick: &Picked,
) -> Option<&'a str> {
    if pick.context.is_some() || pick.domain.is_some() {
        return None;
    }
    let indexed;
    let id = match &pick.target {
        PickTarget::SketchEntity(id) => id,
        PickTarget::SketchRegion { region, .. } => sole_curve(region)?,
        PickTarget::SketchLoopRegion { outer, holes, .. } if holes.is_empty() => {
            indexed = sketch.loop_region(*outer, holes).ok()?;
            sole_curve(&indexed)?
        }
        _ => return None,
    };
    let curve = map.0.get(id)?.curve_id.as_deref()?;
    let entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id == *id && entity.sketch == sketch.id)?;
    (entity.construction != Some(true)
        && entity.centerline != Some(true)
        && matches!(
            entity.definition,
            EntityDefinition::Free(PlanarCurve::Ellipse { range: None, .. })
        ))
    .then_some(curve)
}

pub(super) fn profile<'a>(
    ir: &'a CadIr,
    lineage: &Lineage,
    profile: &ProfileRef,
    nesting: Option<LoopNesting>,
) -> Result<(&'a Sketch, u64, Value), CodecError> {
    let Picks::Named(picks) = &profile.picks else {
        return Err(refuse("has an unsupported profile"));
    };
    let sketch = picks
        .as_slice()
        .first()
        .and_then(|pick| match &pick.target {
            PickTarget::Sketch(id)
            | PickTarget::SketchRegion { sketch: id, .. }
            | PickTarget::SketchLoopRegion { sketch: id, .. } => Some(id),
            PickTarget::SketchEntity(id) => ir
                .design
                .sketch_entities
                .iter()
                .find(|e| &e.id == id)
                .map(|e| &e.sketch),
            _ => None,
        })
        .ok_or_else(|| refuse("has an unsupported profile"))?;
    let entity_map = lineage
        .sketches
        .get(sketch)
        .ok_or_else(|| refuse("sketch feature has not been written"))?;
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| &s.id == sketch)
        .ok_or_else(|| refuse("sketch is missing"))?;
    let whole = match picks.as_slice() {
        [pick]
            if matches!(pick.target, PickTarget::Sketch(_))
                && pick.context.is_none()
                && pick.domain.is_none() =>
        {
            Some(pick)
        }
        _ => None,
    };
    let profiles = match nesting {
        Some(LoopNesting::EveryLevel) if whole.is_some() => json!({"type": "all"}),
        None | Some(LoopNesting::Alternate) => {
            let ellipse = match picks.as_slice() {
                [pick] => picked_ellipse(ir, sketch, entity_map, pick),
                _ => None,
            };
            match ellipse {
                Some(curve) => json!({"type":"curves","loops":[[curve]]}),
                None => profile_selection(ir, sketch, entity_map, profile, whole)?,
            }
        }
        _ => return Err(refuse("has unsupported profile loop nesting")),
    };
    let sketch_id = *lineage
        .features
        .get(&sketch.owner)
        .ok_or_else(|| refuse("sketch feature is missing"))?;
    Ok((sketch, sketch_id, profiles))
}

pub(super) fn operation(boolean: Option<&Boolean>) -> Result<&'static str, CodecError> {
    let operation = match boolean {
        Some(Boolean::NewBody) => "new_body",
        Some(Boolean::Apply { op, .. }) => match op {
            BooleanOp::Join => "join",
            BooleanOp::Cut => "cut",
            BooleanOp::Intersect => "intersect",
            _ => return Err(refuse("has an unsupported boolean")),
        },
        _ => return Err(refuse("has an unsupported boolean")),
    };
    Ok(operation)
}

pub(super) fn set_targets(
    result: &mut Value,
    lineage: &Lineage,
    boolean: Option<&Boolean>,
) -> Result<(), CodecError> {
    if let Some(Boolean::Apply {
        targets: Some(targets),
        ..
    }) = boolean
    {
        if *targets != Targets::unread(Anchor::Input) {
            let Targets::Selected(selection) = targets else {
                return Err(refuse("has unsupported targets"));
            };
            let Picks::Named(picks) = &selection.picks else {
                return Err(refuse("has unsupported targets"));
            };
            let names = picks
                .as_slice()
                .iter()
                .map(|pick| {
                    resolve_body(lineage, pick, picks.as_slice().len() == 1)?
                        .cloned()
                        .ok_or_else(|| refuse("target body has not been written"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            result["targets"] = json!(names);
        }
    }
    Ok(())
}

fn profile_selection(
    ir: &CadIr,
    sketch: &Sketch,
    map: &super::sketch::SketchEntityMap,
    profile: &ProfileRef,
    whole: Option<&Picked>,
) -> Result<Value, CodecError> {
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).map_err(refuse)?;
    let taken = match arrangement.taken_in(profile, sketch) {
        Ok(taken) => taken,
        Err(_) if whole.is_some() && is_single_closed_non_analytic_sketch(ir, &sketch.id) => {
            return Ok(json!({"type": "all"}));
        }
        Err(error) => return Err(refuse(error)),
    };
    let faces = arrangement.faces().map_err(refuse)?;
    if whole.is_some_and(|pick| {
        pick.native.is_none() || is_single_closed_non_analytic_sketch(ir, &sketch.id)
    }) && !faces.faces().is_empty()
        && taken.iter().flatten().count() == faces.faces().len()
    {
        return Ok(json!({"type": "all"}));
    }
    let mut loops = Vec::new();
    let entities: std::collections::BTreeMap<_, _> = ir
        .design
        .sketch_entities
        .iter()
        .rev()
        .map(|e| (&e.id, e))
        .collect();
    for index in taken.into_iter().flatten() {
        let face = faces
            .faces()
            .get(index)
            .ok_or_else(|| refuse("has an invalid region"))?;
        if face.pinched || face.outer.iter().any(|usage| usage.doubled) {
            return Err(refuse("has an unsupported region boundary"));
        }
        let mut sides = BTreeMap::new();
        for usage in &face.outer {
            let curve = map
                .0
                .get(&usage.entity)
                .and_then(|entry| entry.curve_id.as_ref())
                .ok_or_else(|| refuse("region curve has not been written"))?;
            let entity = entities
                .get(&usage.entity)
                .copied()
                .ok_or_else(|| refuse("region entity is missing"))?;
            let geometry = match &entity.definition {
                EntityDefinition::Free(curve) => Some(curve),
                EntityDefinition::Defined { solved, .. } => solved.as_ref(),
            };
            let side = match geometry {
                Some(PlanarCurve::Line { .. }) => {
                    if usage.reversed {
                        "right"
                    } else {
                        "left"
                    }
                }
                Some(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }) => {
                    if usage.reversed {
                        "outside"
                    } else {
                        "inside"
                    }
                }
                _ => return Err(refuse("has an unsupported region curve")),
            };
            sides
                .entry(curve)
                .and_modify(|existing| {
                    if *existing != side {
                        *existing = "both";
                    }
                })
                .or_insert(side);
        }
        if sides.is_empty() {
            return Err(refuse("has an empty region"));
        }
        loops.push(
            sides
                .into_iter()
                .map(|(curve, side)| json!({"curve": curve, "side": side}))
                .collect::<Vec<_>>(),
        );
    }
    if loops.is_empty() {
        return Err(refuse("has no selected regions"));
    }
    Ok(json!({"type": "sided_curves", "loops": loops}))
}

pub(super) fn resolve_body<'a>(
    lineage: &'a Lineage,
    pick: &cadmpeg_ir::design::selection::Picked,
    single: bool,
) -> Result<Option<&'a String>, CodecError> {
    let feature = match &pick.target {
        PickTarget::Feature(id) | PickTarget::FeatureResult(id) => Some(id),
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Body,
            feature,
            ..
        }) => Some(feature),
        _ => None,
    };
    if let Some(id) = feature {
        lineage.require_feature(id)?;
    }
    let resolved = feature
        .and_then(|id| lineage.feature_bodies.get(id))
        .or_else(|| {
            pick.resolved.as_ref().and_then(|resolved| {
                resolved.iter().find_map(|entity| match entity {
                    EntityRef::Body(id) => lineage.body_ids.get(id),
                    _ => None,
                })
            })
        });
    let resolved = if resolved.is_some() {
        resolved
    } else if single
        && lineage.active_bodies.len() == 1
        && matches!(pick.target, PickTarget::Native { .. })
    {
        if lineage.has_untracked_bodies {
            return Err(refuse(
                "target body is untracked after a pattern that allocates bodies",
            ));
        }
        lineage.refuse_omitted_candidate()?;
        Some(&lineage.active_bodies[0])
    } else {
        None
    };
    if let Some(body) = resolved {
        lineage.require_body(body)?;
    }
    Ok(resolved)
}
