// SPDX-License-Identifier: Apache-2.0
//! Lower sketch extrusions.

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch};
use cadmpeg_ir::design::ops::swept::{
    DraftNeutral, Extrude, ExtrudeOption, ExtrudeOrigin, HoleDraft,
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, LoopNesting, ProfileRef, SymmetricMeasure};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked, Picks, SketchRegion};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use serde_json::Value;
use std::collections::BTreeMap;

use super::lower::{Lineage, LoweredFeature};
use crate::history::boolean_name;

use super::planes::FRAME_AGREEMENT as ORIGIN_PLANE_PARALLEL_SINE;
const ORIGIN_PLANE_OFFSET_TOLERANCE: f64 = 1e-9;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft extrude {message}"))
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    item: &LoweredFeature,
    configuration: Option<&cadmpeg_ir::design::ids::ConfigurationId>,
    extrude: &Extrude,
    limits: &ResourceLimits,
) -> Result<(Value, cadmpeg_ir::design::ids::SketchId), CodecError> {
    let (feature, id, suppressed) = (&item.feature, item.id, item.suppressed);
    let name = feature.name.as_deref().unwrap_or("Extrude");
    if extrude
        .options()
        .any(|option| !matches!(option, ExtrudeOption::Origin | ExtrudeOption::Draft))
    {
        return Err(refuse("has unsupported options"));
    }
    if !matches!(extrude.output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("has a non-solid output"));
    }
    let (sketch, sketch_id, profiles) = profile(ir, lineage, &extrude.profile, extrude.loops)?;
    let operation = operation(extrude.output.boolean.as_ref())?;
    let normal = lineage.fixed_normals.get(&sketch.id);
    let normal = normal.and_then(|&[x, y, z]| UnitVector3::new(Vector3::new(x, y, z)));
    let Some(Dimension::Literal(reversed)) = extrude.normal_reversal(normal) else {
        return Err(refuse("has an unsupported direction"));
    };
    let side = |against| if against { "negative" } else { "positive" };
    let mut extent = json!({"direction": side(reversed)});
    let dim = |d| {
        super::expr::dimension(
            Some(d),
            &lineage.parameters,
            cadmpeg_ir::scalar::Length::get,
            " mm",
        )
    };
    let against = extrude
        .span
        .as_ref()
        .and_then(Span::one_sided)
        .is_some_and(|(_, against)| against);
    let depth_of =
        |amount: &Dimension<Length>| ir.dimension_value(amount).ok().flatten().map(Length::get);
    let check_positive = |label: &str, amount: &Dimension<Length>| -> Result<(), CodecError> {
        if let Some(depth) = depth_of(amount) {
            if depth == 0.0 {
                return Err(refuse(&format!("has a zero {label} depth")));
            }
            if depth < 0.0 {
                return Err(refuse(&format!("has a negative {label} depth")));
            }
        }
        Ok(())
    };
    match &extrude.span {
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::AtOrigin, Limit::Amount(amount)) | (Limit::Amount(amount), Limit::AtOrigin) => {
                let depth = depth_of(amount);
                if depth == Some(0.0) {
                    return Err(refuse("has a zero depth"));
                }
                let turned = depth.is_some_and(|depth| depth < 0.0);
                let distance = dim(amount)?;
                extent["distance"] = json!(match amount {
                    _ if !turned => distance,
                    Dimension::Literal(depth) => format!("{} mm", -depth.get()),
                    _ => format!("-({distance})"),
                });
                extent["direction"] = json!(side(reversed ^ against ^ turned));
            }
            (Limit::Amount(second), Limit::Amount(first)) => {
                check_positive("first", first)?;
                check_positive("second", second)?;
                extent["distance"] = json!(dim(first)?);
                extent["distance2"] = json!(dim(second)?);
            }
            (start @ (Limit::AtOrigin | Limit::ThroughAll), Limit::ThroughAll) => {
                extent["distance"] = json!("1 mm");
                extent["through_all"] = json!(true);
                if matches!(start, Limit::ThroughAll) {
                    extent["through_all2"] = json!(true);
                }
            }
            (Limit::Amount(second), Limit::ThroughAll) => {
                check_positive("second", second)?;
                extent["distance"] = json!("1 mm");
                extent["through_all"] = json!(true);
                extent["distance2"] = json!(dim(second)?);
            }
            (Limit::ThroughAll, Limit::Amount(first)) => {
                check_positive("first", first)?;
                extent["distance"] = json!(dim(first)?);
                extent["through_all2"] = json!(true);
            }
            (Limit::AtOrigin | Limit::Amount(_), _) => {
                return Err(refuse("has an unsupported end limit"));
            }
            _ => return Err(refuse("has an unsupported span")),
        },
        Some(Span::Symmetric {
            amount: Some(value),
            measure,
            limit: None,
        }) => {
            let resolved = (*measure).or_else(|| {
                ir.resolve_symmetric_extrude_measure(&feature.id, configuration, limits)
            });
            let Some(measure) = resolved else {
                return Err(refuse("has an unsupported span"));
            };
            if depth_of(value) == Some(0.0) {
                return Err(refuse("has a zero depth"));
            }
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
            let resolved = plane
                .resolved
                .as_ref()
                .ok_or_else(|| refuse("has an unresolved origin plane"))?;
            let (origin, normal) = lineage
                .sketch_frames
                .get(&sketch.id)
                .ok_or_else(|| refuse("sketch frame is missing"))?;
            let (_, offset) = UnitVector3::normalized(Vector3::from(*normal))
                .and_then(|normal| {
                    parallel::planes(
                        (Point3::from(*origin), normal),
                        (resolved.origin.get(), resolved.normal),
                        ORIGIN_PLANE_PARALLEL_SINE,
                    )
                })
                .ok_or_else(|| refuse("has a non-parallel origin plane"))?;
            if offset.abs() > ORIGIN_PLANE_OFFSET_TOLERANCE {
                extent["start_offset"] = json!(format!("{offset} mm"));
            }
            if !super::planes::fixed(plane) {
                lineage
                    .losses
                    .borrow_mut()
                    .extend(ListedExportLoss::ValueUnwritable.note(
                        "SolidCraft",
                        "writes a literal start offset in place of a linked start plane",
                        [feature.id.to_string()],
                    ));
            }
        }
        _ => return Err(refuse("has an unsupported origin")),
    }
    if let Some(draft) = &extrude.draft {
        let (near, far) = if against {
            (&draft.start, &draft.end)
        } else {
            (&draft.end, &draft.start)
        };
        if !matches!(draft.neutral, None | Some(DraftNeutral::Origin))
            || !matches!(draft.holes, None | Some(HoleDraft::WithRegion))
            || (far.is_some() && extent.get("distance2").is_none())
            || (near.is_some() && far.is_none() && extent.get("distance2").is_some())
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
        if let Some(value) = near {
            extent["taper"] = json!(angle(value)?);
        }
        if let Some(value) = far {
            extent["taper2"] = json!(angle(value)?);
        }
    }
    let mut result = json!({"id": id, "name": name, "suppressed": suppressed, "type": "extrude", "sketch": sketch_id, "profiles": profiles, "extent": extent, "operation": operation});
    set_targets(&mut result, lineage, extrude.output.boolean.as_ref())?;
    let mut losses = lineage.losses.borrow_mut();
    losses.extend(
        ListedExportLoss::ValueUnwritable.note(
            "SolidCraft",
            "stores no option for these source options, whose effect is not established",
            extrude
                .native_options
                .keys()
                .map(|option| format!("{} {option}", feature.id)),
        ),
    );
    losses.extend(
        ListedExportLoss::FeatureLowered.note(
            "SolidCraft",
            "writes a solid for the form of the result that these features do not state",
            extrude
                .output
                .body
                .is_none()
                .then(|| feature.id.to_string()),
        ),
    );
    losses.extend(
        ListedExportLoss::ValueUnwritable.note(
            "SolidCraft",
            "writes the sketch normal in place of the unread reference of a direction",
            extrude
                .direction_inputs()
                .iter()
                .map(|_| feature.id.to_string()),
        ),
    );
    drop(losses);
    Ok((result, sketch.id.clone()))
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
        .map(|entity| entity.definition.solved_curve())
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

/// The one sketch that `picks` lie on, its written entities, and its feature.
pub(super) fn picked_sketch<'a, 'l>(
    ir: &'a CadIr,
    lineage: &'l Lineage,
    picks: &OrderedSelection,
) -> Result<(&'a Sketch, &'l super::sketch::SketchEntityMap, u64), &'static str> {
    let id = picks
        .sketch(&ir.design.sketch_entities)
        .ok_or("has picks outside one sketch")?;
    let unwritten = "picks a sketch that is not written";
    let entities = lineage.sketches.get(id).ok_or(unwritten)?;
    let mut sketches = ir.design.sketches.iter();
    let sketch = sketches.find(|item| item.id == *id).ok_or(unwritten)?;
    let feature = lineage.features.get(&sketch.owner).ok_or(unwritten)?;
    Ok((sketch, entities, *feature))
}

/// Whether `profile` takes what a name of the whole of `sketch` takes.
pub(super) fn takes_whole_sketch(ir: &CadIr, sketch: &Sketch, profile: &ProfileRef) -> bool {
    let Picks::Named(picks) = &profile.picks else {
        return false;
    };
    // A sketch whose curves are not arranged still states its own name.
    picks
        .as_slice()
        .iter()
        .all(|pick| matches!(pick.target, PickTarget::Sketch(_)))
        || Arrangement::within(
            &ir.design.sketch_entities,
            &sketch.id,
            ir.tolerances.linear.get(),
        )
        .and_then(|arrangement| {
            let taken = arrangement.taken_as_alternate(profile, sketch, None)?;
            arrangement.takes_whole(&taken, LoopNesting::Alternate)
        }) == Ok(true)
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
    let (sketch, entity_map, sketch_id) = picked_sketch(ir, lineage, profile).map_err(refuse)?;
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
    let ellipse = match picks.as_slice() {
        [pick] => picked_ellipse(ir, sketch, entity_map, pick),
        _ => None,
    };
    let profiles = match (nesting, ellipse) {
        (Some(LoopNesting::EveryLevel), _) if whole.is_some() => json!({"type": "all"}),
        (None | Some(LoopNesting::Alternate), Some(curve)) => {
            json!({"type":"curves","loops":[[curve]]})
        }
        _ => profile_selection(ir, sketch, entity_map, profile, nesting, whole)?,
    };
    Ok((sketch, sketch_id, profiles))
}

pub(super) fn operation(boolean: Option<&Boolean>) -> Result<&'static str, CodecError> {
    match boolean {
        Some(Boolean::NewBody) => Some("new_body"),
        Some(Boolean::Apply { op, .. }) => boolean_name(op),
        _ => None,
    }
    .ok_or_else(|| refuse("has an unsupported boolean"))
}

pub(super) fn set_targets(
    result: &mut Value,
    lineage: &Lineage,
    boolean: Option<&Boolean>,
) -> Result<(), CodecError> {
    if let Some(Boolean::Apply { targets, .. }) = boolean {
        if let Some(bodies) = super::body_ops::targets(lineage, targets.as_ref())? {
            result["targets"] = json!(bodies);
        }
    }
    Ok(())
}

fn profile_selection(
    ir: &CadIr,
    sketch: &Sketch,
    map: &super::sketch::SketchEntityMap,
    profile: &ProfileRef,
    nesting: Option<LoopNesting>,
    whole: Option<&Picked>,
) -> Result<Value, CodecError> {
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).map_err(refuse)?;
    let taken = match arrangement.taken_as_alternate(profile, sketch, nesting) {
        Ok(taken) => taken,
        Err(_) if whole.is_some() && is_single_closed_non_analytic_sketch(ir, &sketch.id) => {
            return Ok(json!({"type": "all"}));
        }
        Err(error) => return Err(refuse(error)),
    };
    if whole.is_some_and(|pick| {
        pick.native.is_none() || is_single_closed_non_analytic_sketch(ir, &sketch.id)
    }) && arrangement
        .takes_whole(&taken, LoopNesting::EveryLevel)
        .map_err(refuse)?
    {
        return Ok(json!({"type": "all"}));
    }
    let faces = arrangement.faces().map_err(refuse)?;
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
            let geometry = entity.definition.solved_curve();
            let side = crate::history::curve_side(geometry, usage.reversed)
                .ok_or_else(|| refuse("has an unsupported region curve"))?;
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
        if lineage.body_counter.is_uncounted() {
            return Err(refuse(
                "target body is untracked after a feature that allocates bodies",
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

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::construction::{
        Construction, ConstructionInput, InputReference, InputRole, PlaneValue, Relation, Subject,
    };
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::selection::{Anchor, BoundaryUse, PrincipalEntity};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;

    fn extrude_ir(doc: &Value) -> (CadIr, super::super::lower::LoweredDesign) {
        let ir = crate::test_support::design_ir(doc);
        let mut lowered = super::super::lower::lower(&ir).unwrap();
        let sketch = &ir.design.sketches[0];
        let sketch_item = &lowered.features[0];
        let (written, entities) = super::super::sketch::record(
            &super::super::sketch::SketchSource::new(&ir),
            &sketch.id,
            sketch_item.id,
            sketch_item.feature.name.as_deref().unwrap_or("Sketch"),
            false,
            false,
            &lowered.lineage,
        )
        .unwrap();
        let _ = written;
        lowered.lineage.sketches.insert(sketch.id.clone(), entities);
        let frame = super::super::sketch::sketch_plane_frame(match &sketch.plane {
            cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(p) => p,
            cadmpeg_ir::design::ops::sketch::SketchPlane::Block => panic!("placed"),
        })
        .unwrap();
        lowered
            .lineage
            .sketch_frames
            .insert(sketch.id.clone(), frame);
        (ir, lowered)
    }

    fn base_doc(extent: &Value) -> Value {
        json!({
            "format": "solidcraft/87",
            "name": "Ext",
            "units": "mm",
            "params": [],
            "features": [
                cadmpeg_test_support::solidcraft::rectangle(
                    1,
                    "Sketch",
                    &json!({"type": "origin", "name": "XY"}),
                    [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                ),
                {
                    "id": 2,
                    "name": "Extrude1",
                    "type": "extrude",
                    "sketch": 1,
                    "profiles": {"type": "all"},
                    "extent": extent,
                    "operation": "new_body"
                }
            ]
        })
    }

    #[test]
    fn a_region_that_covers_the_sketch_takes_the_whole_sketch() {
        let (ir, _) = extrude_ir(&base_doc(
            &json!({"distance": "5 mm", "direction": "positive"}),
        ));
        let sketch = &ir.design.sketches[0];
        let outer = ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| {
                matches!(
                    entity.definition,
                    EntityDefinition::Free(PlanarCurve::Line { .. })
                )
            })
            .map(|entity| BoundaryUse::whole(entity.id.clone()))
            .collect();
        let pick = Picked::new(PickTarget::SketchRegion {
            sketch: sketch.id.clone(),
            region: SketchRegion {
                outer,
                ..SketchRegion::new()
            },
        });
        let region = ProfileRef::named(Anchor::Input, vec![pick]).unwrap();
        assert!(takes_whole_sketch(&ir, sketch, &region));
    }

    #[test]
    fn amount_and_through_all_writes_both_sides() {
        let (ir, lowered) = extrude_ir(&base_doc(&json!({
            "distance2": "5 mm",
            "through_all": true,
            "direction": "positive"
        })));
        let item = &lowered.features[1];
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(ext) =
            &item.feature.definition.operation
        else {
            panic!("extrude");
        };
        let limits = ResourceLimits::default();
        let (written, _) = record(&ir, &lowered.lineage, item, None, ext, &limits)
            .expect("Amount + ThroughAll should write");
        assert_eq!(written["extent"]["through_all"], true);
        assert_eq!(written["extent"]["distance2"], "5 mm");
    }

    #[test]
    fn live_start_plane_reports_baked_link_loss() {
        let (ir, lowered) = extrude_ir(&base_doc(&json!({
            "distance": "10 mm",
            "direction": "positive"
        })));
        let item = &lowered.features[1];
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(ext) =
            &item.feature.definition.operation
        else {
            panic!("extrude");
        };
        let mut ext = ext.as_ref().clone();
        let pick = cadmpeg_test_support::design::picked(PickTarget::Principal {
            entity: PrincipalEntity::XyPlane,
            container: None,
        });
        ext.origin = Some(ExtrudeOrigin::Plane(Construction {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Offset,
                }),
                reference: Some(InputReference::Picks(pick)),
                ..ConstructionInput::new()
            }],
            after: vec![],
            solution: None,
            mode: None,
            resolved: Some(PlaneValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 3.0)).unwrap(),
                normal: UnitVector3::Z_AXIS,
                x_axis: UnitVector3::X_AXIS,
            }),
            resolved_in: BTreeMap::new(),
        }));
        let limits = ResourceLimits::default();
        let (written, _) = record(&ir, &lowered.lineage, item, None, &ext, &limits).unwrap();
        assert_eq!(written["extent"]["start_offset"], "3 mm");
        assert!(
            !lowered.lineage.losses.borrow().is_empty(),
            "baking a live start plane emitted zero losses"
        );

        // An origin plane 1e-3 rad from the sketch plane is not parallel to it.
        let Some(ExtrudeOrigin::Plane(plane)) = &mut ext.origin else {
            panic!("plane origin");
        };
        let tilted = cadmpeg_ir::math::Vector3::new(1.0e-3, 0.0, 1.0);
        plane.resolved = Some(PlaneValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 3.0)).unwrap(),
            normal: UnitVector3::normalized(tilted).unwrap(),
            x_axis: UnitVector3::Y_AXIS,
        });
        assert!(matches!(
            record(&ir, &lowered.lineage, item, None, &ext, &limits),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn two_sided_extrude_rejects_zero_or_negative_amounts() {
        let (ir, lowered) = extrude_ir(&base_doc(&json!({
            "distance": "5 mm",
            "direction": "positive"
        })));
        let item = &lowered.features[1];
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(ext) =
            &item.feature.definition.operation
        else {
            panic!("extrude");
        };
        let limits = ResourceLimits::default();
        for bad in [-2.0, 0.0] {
            let mut ext = ext.as_ref().clone();
            ext.span = Some(Span::Between {
                start: Box::new(Limit::Amount(Dimension::Literal(Length::new(bad).unwrap()))),
                end: Box::new(Limit::Amount(Dimension::Literal(Length::new(5.0).unwrap()))),
            });
            let res = record(&ir, &lowered.lineage, item, None, &ext, &limits);
            assert!(
                res.is_err(),
                "two-sided extrude accepted start={bad}: {res:?}"
            );
            let mut rev = ext.clone();
            rev.span = Some(Span::Between {
                start: Box::new(Limit::ThroughAll),
                end: Box::new(Limit::Amount(Dimension::Literal(Length::new(bad).unwrap()))),
            });
            let res = record(&ir, &lowered.lineage, item, None, &rev, &limits);
            assert!(
                res.is_err(),
                "through-all + amount extrude accepted end={bad}: {res:?}"
            );
        }
    }

    #[test]
    fn symmetric_extrude_rejects_a_zero_amount() {
        let (ir, lowered) = extrude_ir(&base_doc(&json!({
            "distance": "10 mm",
            "direction": "symmetric",
            "convention": "total_distance"
        })));
        let item = &lowered.features[1];
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(ext) =
            &item.feature.definition.operation
        else {
            panic!("extrude");
        };
        let mut ext = ext.as_ref().clone();
        ext.span = Some(Span::symmetric(
            Dimension::Literal(Length::new(0.0).unwrap()),
            SymmetricMeasure::Total,
        ));
        let limits = ResourceLimits::default();
        let written = record(&ir, &lowered.lineage, item, None, &ext, &limits);
        assert!(
            matches!(&written, Err(CodecError::NotImplemented(reason)) if reason.contains("zero depth")),
            "{written:?}"
        );
    }

    #[test]
    fn reversed_symmetric_extrude_writes_symmetric() {
        let (ir, lowered) = extrude_ir(&base_doc(&json!({
            "distance": "10 mm",
            "direction": "symmetric",
            "convention": "total_distance"
        })));
        let item = &lowered.features[1];
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(ext) =
            &item.feature.definition.operation
        else {
            panic!("extrude");
        };
        let mut ext = ext.as_ref().clone();
        ext.direction = Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        });
        let limits = ResourceLimits::default();
        let (written, _) = record(&ir, &lowered.lineage, item, None, &ext, &limits)
            .expect("reversed symmetric extrude should succeed");
        assert_eq!(written["extent"]["direction"], "symmetric");
    }
}
