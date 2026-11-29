// SPDX-License-Identifier: Apache-2.0
//! Compare unwritten sketches with the retained native projection.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::design;
use crate::writer::primitives::f3d_native;

fn unique_native_refs<'a, T: 'a>(
    records: impl IntoIterator<Item = &'a T>,
    native_ref: impl Fn(&'a T) -> Option<&'a str>,
) -> BTreeMap<&'a str, Option<&'a T>> {
    let mut indexed = BTreeMap::new();
    for record in records {
        if let Some(id) = native_ref(record) {
            indexed
                .entry(id)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(record));
        }
    }
    indexed
}

pub(super) fn unwritten_sketch_edits(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    planar: bool,
    spatial: bool,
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
    compare(
        ctx,
        target,
        &native,
        native_design.as_ref(),
        projected,
        planar,
        spatial,
    )
}

fn compare(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    native: &crate::native::F3dNative,
    native_design: Option<&crate::design::feature_project::ProjectedParameterDesign>,
    mut projected: crate::design::sketch_project::SketchDesign,
    planar: bool,
    spatial: bool,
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
    let original_refs =
        unique_native_refs(&projected.sketches, |sketch| sketch.native_ref.as_deref());
    sketches.extend(target.design.sketches.iter().filter_map(|sketch| {
        let stored = originals.get(&sketch.id).copied().or_else(|| {
            sketch
                .native_ref
                .as_deref()
                .and_then(|id| original_refs.get(id).copied().flatten())
        });
        let Some(stored) = stored else {
            return (native_design.is_some()
                && design::root_scope(target).is_some()
                && sketch.native_ref.is_none())
            .then(|| sketch.id.to_string());
        };
        let frame_changed = match &sketch.plane {
            SketchPlane::Placed(plane) => plane.resolved != stored_frame(stored.placement),
            SketchPlane::Block => true,
        };
        (sketch.id != stored.id
            || frame_changed
            || (native_design.is_some() && sketch.name != stored.name))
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
        let spatial_projection = crate::design::sketch_project::project_spatial_sketch_design(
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
        model.spatial_sketches = spatial_projection.sketches;
        model.spatial_sketch_entities = spatial_projection.entities;
        if let Some(design) = native_design.filter(|_| spatial) {
            drop(crate::design::sketch_names::bind_sketch_names(
                &design.features,
                &native.design_parameter_scopes,
                &native.design_sketch_placements,
                &mut [],
                &mut model.spatial_sketches,
            ));
        }
        if spatial {
            model.spatial_sketch_constraints =
                crate::design::sketch_project::project_spatial_sketch_constraints(
                    &native.design_sketch_placements,
                    &native.sketch_relations,
                    &native.sketch_points,
                    &native.sketch_curve_identities,
                    &native.sketch_surfaces,
                    &model.spatial_sketch_entities,
                );
        }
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
        if spatial {
            model.spatial_sketch_constraints.extend(
                crate::design::dimensions::project_spatial_dimension_constraints(
                    &inputs,
                    &model.spatial_sketches,
                    &model.spatial_sketch_entities,
                    target.tolerances.linear.get(),
                ),
            );
        }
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
        Some(crate::design_v11::sketch::retained_sketches(
            ctx,
            &model,
            (&native.sketch_curve_identities, &native.sketch_points),
            (&target.design.sketches, &target.design.spatial_sketches),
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
    let entity_refs = unique_native_refs(
        retained.iter().flat_map(|retained| &retained.entities),
        |entity| entity.native_ref.as_deref(),
    );
    let retained_sketches = retained
        .iter()
        .flat_map(|retained| &retained.sketches)
        .map(|sketch| (&sketch.id, sketch))
        .collect::<BTreeMap<_, _>>();
    let sketch_refs = unique_native_refs(
        retained.iter().flat_map(|retained| &retained.sketches),
        |sketch| sketch.native_ref.as_deref(),
    );
    for sketch in &target.design.sketches {
        let stored = retained_sketches.get(&sketch.id).copied().or_else(|| {
            sketch
                .native_ref
                .as_deref()
                .and_then(|id| sketch_refs.get(id).copied().flatten())
        });
        if stored.is_some_and(|stored| {
            sketch.id != stored.id
                || sketch.plane != stored.plane
                || sketch.solve.state != stored.solve.state
                || sketch.native_options != stored.native_options
                || sketch.source_settings != stored.source_settings
                || sketch.native_ref != stored.native_ref
        }) {
            sketches.insert(sketch.id.to_string());
        }
    }
    for entity in &target.design.sketch_entities {
        let stored = projected_entities.get(&entity.id).copied().or_else(|| {
            entity
                .native_ref
                .as_deref()
                .and_then(|id| entity_refs.get(id).copied().flatten())
        });
        let changed = match stored {
            Some(stored) => stored != entity,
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
    let projected_constraints = retained
        .iter()
        .flat_map(|retained| &retained.constraints)
        .map(|constraint| (&constraint.id, constraint))
        .collect::<BTreeMap<_, _>>();
    let constraint_refs = unique_native_refs(
        retained.iter().flat_map(|retained| &retained.constraints),
        |constraint| constraint.native_ref.as_deref(),
    );
    let edited_constraints = target
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| {
            let baseline = projected_constraints
                .get(&constraint.id)
                .copied()
                .or_else(|| {
                    constraint
                        .native_ref
                        .as_deref()
                        .and_then(|id| constraint_refs.get(id).copied().flatten())
                });
            let fields_changed = originals.get(&constraint.id).is_some_and(|stored| {
                constraint.name != stored.name
                    || constraint.active != stored.active.map(Dimension::Literal)
            }) || baseline.is_some_and(|stored| {
                constraint.id != stored.id
                    || constraint.sketch != stored.sketch
                    || constraint.native_options != stored.native_options
                    || constraint.source_settings != stored.source_settings
                    || constraint.native_ref != stored.native_ref
            });
            let relation_changed = baseline.is_some_and(|stored| {
                matches!(
                    stored.relation,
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
                ) && stored.relation != constraint.relation
            });
            let added = retained.is_some()
                && native_design.is_some()
                && constraint.native_ref.is_none()
                && baseline.is_none();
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
    if planar {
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
    }
    if spatial {
        let original_sketches = retained
            .iter()
            .flat_map(|retained| &retained.spatial)
            .map(|sketch| (&sketch.id, sketch))
            .collect::<BTreeMap<_, _>>();
        let sketch_refs = unique_native_refs(
            retained.iter().flat_map(|retained| &retained.spatial),
            |sketch| sketch.native_ref.as_deref(),
        );
        let original_entities = retained
            .iter()
            .flat_map(|retained| &retained.spatial_entities)
            .map(|entity| (&entity.id, entity))
            .collect::<BTreeMap<_, _>>();
        let entity_refs = unique_native_refs(
            retained
                .iter()
                .flat_map(|retained| &retained.spatial_entities),
            |entity| entity.native_ref.as_deref(),
        );
        let original_constraints = retained
            .iter()
            .flat_map(|retained| &retained.spatial_constraints)
            .map(|constraint| (&constraint.id, constraint))
            .collect::<BTreeMap<_, _>>();
        let constraint_refs = unique_native_refs(
            retained
                .iter()
                .flat_map(|retained| &retained.spatial_constraints),
            |constraint| constraint.native_ref.as_deref(),
        );
        let mut sketches = BTreeSet::new();
        for sketch in &target.design.spatial_sketches {
            let stored = original_sketches.get(&sketch.id).copied().or_else(|| {
                sketch
                    .native_ref
                    .as_deref()
                    .and_then(|id| sketch_refs.get(id).copied().flatten())
            });
            let changed = match stored {
                Some(stored) => {
                    sketch.id != stored.id
                        || sketch.solve.state != stored.solve.state
                        || sketch.native_options != stored.native_options
                        || sketch.source_settings != stored.source_settings
                        || sketch.native_ref != stored.native_ref
                        || (native_design.is_some() && sketch.name != stored.name)
                }
                None => {
                    retained.is_some() && native_design.is_some() && sketch.native_ref.is_none()
                }
            };
            if changed {
                sketches.insert(sketch.id.to_string());
            }
        }
        let mut entities = Vec::new();
        for entity in &target.design.spatial_sketch_entities {
            let stored = original_entities.get(&entity.id).copied().or_else(|| {
                entity
                    .native_ref
                    .as_deref()
                    .and_then(|id| entity_refs.get(id).copied().flatten())
            });
            let changed = match stored {
                Some(stored) => stored != entity,
                None => {
                    retained.is_some() && native_design.is_some() && entity.native_ref.is_none()
                }
            };
            if changed {
                sketches.insert(entity.sketch.to_string());
                entities.push(entity.id.to_string());
            }
        }
        let mut constraints = Vec::new();
        for constraint in &target.design.spatial_sketch_constraints {
            let stored = original_constraints
                .get(&constraint.id)
                .copied()
                .or_else(|| {
                    constraint
                        .native_ref
                        .as_deref()
                        .and_then(|id| constraint_refs.get(id).copied().flatten())
                });
            let changed = match stored {
                Some(stored) => {
                    constraint.id != stored.id
                        || constraint.sketch != stored.sketch
                        || constraint.name != stored.name
                        || constraint.active != stored.active
                        || constraint.native_options != stored.native_options
                        || constraint.source_settings != stored.source_settings
                        || constraint.native_ref != stored.native_ref
                        || (!matches!(stored.relation, SketchRelation::Native { .. })
                            && stored.relation != constraint.relation)
                }
                None => {
                    retained.is_some() && native_design.is_some() && constraint.native_ref.is_none()
                }
            };
            if changed {
                sketches.insert(constraint.sketch.to_string());
                constraints.push(constraint.id.to_string());
            }
        }
        losses.extend(cadmpeg_ir::codec::write::edit_dropped(
            EntityKind::DesignSpatialSketch,
            "F3D",
            reason,
            sketches,
        ));
        losses.extend(cadmpeg_ir::codec::write::edit_dropped(
            EntityKind::DesignSpatialSketchEntity,
            "F3D",
            reason,
            entities,
        ));
        losses.extend(cadmpeg_ir::codec::write::edit_dropped(
            EntityKind::DesignSpatialSketchConstraint,
            "F3D",
            reason,
            constraints,
        ));
    }
    Ok(losses)
}
