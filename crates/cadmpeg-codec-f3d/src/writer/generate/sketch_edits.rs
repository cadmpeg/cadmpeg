// SPDX-License-Identifier: Apache-2.0
//! Compare unwritten sketches with the retained native projection.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::design;
use crate::writer::primitives::f3d_native;

pub(super) fn unwritten_sketch_edits(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
) -> Result<Vec<LossNote>, CodecError> {
    let Some(native) = f3d_native(ctx, target)? else {
        return Ok(Vec::new());
    };
    let projected = crate::design::sketch_project::project_sketch_design(
        ctx,
        &crate::design::sketch_project::SketchProjectInputs::new(
            &native.design_sketch_placements,
            &native.sketch_points,
            &native.sketch_curve_identities,
            &native.sketch_relations,
            &native.sketch_texts,
        ),
        target.tolerances.linear.get(),
    )?;
    let native_design = match design::parameters::native_projection(ctx, &native) {
        Ok(design) => Some(design),
        Err(error) if crate::design::decode::record::is_fatal(&error) => return Err(error),
        Err(_) => None,
    };
    planar_edits(ctx, target, &native, native_design.as_ref(), projected)
}

fn planar_edits(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    native: &crate::native::F3dNative,
    native_design: Option<&crate::design::feature_project::ProjectedParameterDesign>,
    mut projected: crate::design::sketch_project::SketchDesign,
) -> Result<Vec<LossNote>, CodecError> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SketchPlane, SketchRelation};
    use cadmpeg_ir::design::projection::sketch::{planar_curve, stored_frame};
    use cadmpeg_ir::schema::EntityKind;

    if let Some(design) = native_design {
        drop(crate::design::sketch_names::bind_sketch_names(
            &design.features,
            &native.design_parameter_scopes,
            &native.design_sketch_placements,
            &mut projected.sketches,
            &mut [],
        ));
    }
    let original = projected
        .entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<BTreeMap<_, _>>();
    let mut edited = target
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            let Some(stored) = original.get(&entity.id) else {
                return false;
            };
            let EntityDefinition::Free(curve) = &entity.definition else {
                return false;
            };
            planar_curve(&stored.geometry).is_some_and(|geometry| {
                curve != &geometry || entity.construction != stored.construction.then_some(true)
            })
        })
        .map(|entity| (&entity.id, entity))
        .collect::<BTreeMap<_, _>>();
    let mut sketches = edited
        .values()
        .map(|entity| entity.sketch.to_string())
        .collect::<BTreeSet<_>>();
    let originals = projected
        .sketches
        .iter()
        .map(|sketch| (&sketch.id, sketch))
        .collect::<BTreeMap<_, _>>();
    sketches.extend(target.design.sketches.iter().filter_map(|sketch| {
        let Some(stored) = originals.get(&sketch.id) else {
            return (native_design.is_some()
                && design::root_scope(target).is_some()
                && sketch.native_ref.is_none())
            .then(|| sketch.id.to_string());
        };
        let frame_changed = match &sketch.plane {
            SketchPlane::Placed(plane) => plane.resolved != stored_frame(stored.placement),
            SketchPlane::Block => true,
        };
        (frame_changed || (native_design.is_some() && sketch.name != stored.name))
            .then(|| sketch.id.to_string())
    }));
    let mut constraints = crate::design::constraints::project_sketch_constraints(
        ctx,
        &native.design_sketch_placements,
        &native.design_parameters,
        (
            &native.sketch_points,
            &native.sketch_curve_identities,
            &native.sketch_texts,
        ),
        &native.sketch_relations,
        &projected.entities,
    )?;
    let retained = if let Some(root) = design::root_scope(target) {
        let mut model = cadmpeg_ir::document::Model::default();
        if let Some(design) = native_design {
            model.features.clone_from(&design.features);
            model.parameters.clone_from(&design.parameters);
        }
        model.sketches.clone_from(&projected.sketches);
        model.sketch_entities.clone_from(&projected.entities);
        let spatial = crate::design::sketch_project::project_spatial_sketch_design(
            ctx,
            &native.design_sketch_placements,
            &native.sketch_points,
            &native.sketch_curve_identities,
            &native.sketch_surfaces,
            &native.sketch_relations,
            crate::design::feature_project::SpatialProfileSearch {
                linear_tolerance: target.tolerances.linear.get(),
                work: crate::design::feature_project::SPATIAL_PROFILE_SEARCH_WORK,
            },
        )?;
        model.spatial_sketches = spatial.sketches;
        model.spatial_sketch_entities = spatial.entities;
        let inputs = crate::design::dimensions::DimensionConstraintInputs {
            placements: &native.design_sketch_placements,
            parameters: &native.design_parameters,
            owners: &native.design_parameter_owners,
            pairs: &native.design_dimension_locus_pairs,
            groups: &native.design_dimension_locus_groups,
            annotation_frames: &native.design_dimension_annotation_frames,
            null_pairs: &native.design_dimension_null_locus_pairs,
            companions: &native.design_parameter_companions,
            recipe_records: &native.design_dimension_recipe_records,
            points: &native.sketch_points,
            curves: &native.sketch_curve_identities,
            entities: &model.sketch_entities,
        };
        constraints.extend(
            crate::design::dimensions::project_dimension_constraints_with_presentations(
                &inputs,
                &native.design_dimension_presentation_frames,
                &model.spatial_sketches,
                target.tolerances.linear.get(),
            ),
        );
        crate::design::dimensions::mark_driven_parameters(
            &mut model.parameters,
            &inputs,
            &native.design_dimension_presentation_frames,
        );
        crate::design::dimensions::bind_offset_dimension_parameters(
            &mut constraints,
            &native.design_parameters,
        );
        model.sketch_constraints.clone_from(&constraints);
        let places = target
            .native
            .namespace("f3d")
            .map(|namespace| crate::design_v11::parameters::owner_places(ctx, namespace))
            .transpose()?
            .unwrap_or_default();
        let scopes = BTreeMap::from([(String::new(), root.definition.clone())]);
        let features = model
            .features
            .iter()
            .map(|feature| feature.id.as_str())
            .collect();
        let baseline_parameters = crate::design_v11::parameters::project(
            &model.parameters,
            &places,
            &scopes,
            &BTreeSet::new(),
            &features,
            &mut Vec::new(),
        );
        Some(crate::design_v11::sketch::retained_planar_constraints(
            ctx,
            &model,
            (&native.sketch_curve_identities, &native.sketch_points),
            &target.design.sketches,
            &root.definition,
            &baseline_parameters,
            target.tolerances.linear.get(),
        )?)
    } else {
        None
    };
    let projected_entities = retained
        .iter()
        .flat_map(|retained| &retained.entities)
        .map(|entity| (&entity.id, entity))
        .collect::<BTreeMap<_, _>>();
    for entity in &target.design.sketch_entities {
        let changed = match projected_entities.get(&entity.id) {
            Some(stored) => *stored != entity,
            None => retained.is_some() && native_design.is_some() && entity.native_ref.is_none(),
        };
        if changed {
            edited.insert(&entity.id, entity);
            sketches.insert(entity.sketch.to_string());
        }
    }
    let originals = constraints
        .iter()
        .map(|constraint| (&constraint.id, constraint))
        .collect::<BTreeMap<_, _>>();
    let projected_relations = retained
        .iter()
        .flat_map(|retained| &retained.constraints)
        .map(|constraint| (&constraint.id, &constraint.relation))
        .collect::<BTreeMap<_, _>>();
    let edited_constraints = target
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| {
            let fields_changed = originals.get(&constraint.id).is_some_and(|stored| {
                constraint.name != stored.name
                    || constraint.active != stored.active.map(Dimension::Literal)
            });
            let relation_changed = projected_relations
                .get(&constraint.id)
                .is_some_and(|stored| {
                    matches!(
                        stored,
                        SketchRelation::Coincident { .. }
                            | SketchRelation::Concentric { .. }
                            | SketchRelation::Collinear { .. }
                            | SketchRelation::Parallel { .. }
                            | SketchRelation::Perpendicular { .. }
                            | SketchRelation::Tangent { .. }
                            | SketchRelation::Curvature { .. }
                            | SketchRelation::Horizontal { .. }
                            | SketchRelation::Vertical { .. }
                            | SketchRelation::Midpoint { .. }
                            | SketchRelation::Symmetric { .. }
                            | SketchRelation::Equal { .. }
                            | SketchRelation::EqualDistance { .. }
                            | SketchRelation::Fixed { .. }
                            | SketchRelation::Distance { .. }
                            | SketchRelation::Angle { .. }
                            | SketchRelation::Radial { .. }
                    ) && **stored != constraint.relation
                });
            let added = retained.is_some()
                && native_design.is_some()
                && constraint.native_ref.is_none()
                && !projected_relations.contains_key(&constraint.id);
            fields_changed || relation_changed || added
        })
        .collect::<Vec<_>>();
    sketches.extend(
        edited_constraints
            .iter()
            .map(|constraint| constraint.sketch.to_string()),
    );
    let reason = "cannot write these sketch edits with the native Design records";
    let mut losses = Vec::new();
    losses.extend(cadmpeg_ir::codec::write::edit_dropped(
        EntityKind::DesignSketch,
        "F3D",
        reason,
        sketches,
    ));
    losses.extend(cadmpeg_ir::codec::write::edit_dropped(
        EntityKind::DesignSketchEntity,
        "F3D",
        reason,
        edited.values().map(|entity| entity.id.to_string()),
    ));
    losses.extend(cadmpeg_ir::codec::write::edit_dropped(
        EntityKind::DesignSketchConstraint,
        "F3D",
        reason,
        edited_constraints
            .iter()
            .map(|constraint| constraint.id.to_string()),
    ));
    Ok(losses)
}
