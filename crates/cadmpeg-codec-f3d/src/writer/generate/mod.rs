// SPDX-License-Identifier: Apache-2.0
//! Source-less F3D archive generation: assemble a ZIP archive from a neutral
//! `CadIr` with no retained source.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Seek, Write};

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::subset_lowering::{lower_subset_curves, SubsetLowering};
use cadmpeg_ir::codec::write::{
    ArenaDisposition, ArenaDispositions, MissingStateForm, NativeDispositions,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::design_v11::configurations::rebase::{rebased, Rebased};
use crate::design_v11::configurations::ActiveRows;
use crate::manifest::{self, GENERATED_DESIGN_ASSET_FOLDER as DESIGN_FOLDER};
use crate::writer::primitives::{configuration_targets, decoded_configurations, f3d_native};
mod attributes;
pub(in crate::writer) mod configuration_root;
pub(in crate::writer) mod configuration_table;
pub(in crate::writer) mod design;
mod index;
mod native_bytes;
pub(crate) mod native_geometry;
pub(in crate::writer) mod pcurve_supports;
mod preconditions;
mod presentation;
mod records;
mod reduce;
mod smbh;
use preconditions::{
    body_members_naming, replaced_by_stamp, shadowing_record_headers, shared_body_visibilities,
    sketch_curve_links_naming, sketch_records_naming, typed_sketch_indices, unowned_sketch_records,
    unreachable_record_headers, unwritable_link_records, unwritable_sketch_records,
    unwritable_tolerant_coedges, unwritable_tolerant_tails,
    validate_source_less_auxiliary_geometry, validate_source_less_design_links,
    validate_source_less_design_ownership, validate_source_less_history_graph,
    validate_source_less_procedural_carriers, validate_source_less_recipes,
    validate_source_less_topology_tolerances, StampMark,
};
use presentation::{BodySelection, GeneratedDesignRegistry};
use records::{encode_design_bulkstream, encode_design_metastream};
use reduce::{DroppedRecords, Failure, Reduction, Stage};
use smbh::encode_smbh;
const DESIGN_BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

/// What [`write_new`] wrote: the model arenas it carries and the losses it
/// charged for the content it dropped or degraded.
pub(super) struct Generated {
    pub(super) coverage: ArenaDispositions,
    pub(super) native: NativeDispositions,
    pub(super) losses: Vec<LossNote>,
    /// Whether the file holds the current geometry in the geometry-true
    /// form where the request names the history-true form.
    pub(super) geometry_true: bool,
}

/// Write a source-less F3D archive of everything in `target` the generator
/// can encode, in the form `missing_states` names for the features whose
/// states it cannot write (cadir-v11.md §3.4), and report the rest as losses
/// (see [`reduce`]).
pub(super) fn write_new(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    missing_states: MissingStateForm,
    writer: &mut dyn Write,
) -> Result<Generated, CodecError> {
    // The history-true form writes the state at its timeline marker, which
    // an evaluation can hold in place of the current state.
    let staged = match missing_states {
        MissingStateForm::HistoryTrue => design::state_at_marker(target, &ctx.policy().limits)?,
        MissingStateForm::GeometryTrue => None,
    };
    let (target, staged_loss) = match &staged {
        Some((staged, loss)) => (staged, loss.clone()),
        None => (target, None),
    };
    // The Design stream stores the state of the active row (f3d.md §1.2).
    let rebased = rebased(target);
    let target = rebased.as_ref().map_or(target, |rebased| &rebased.ir);
    // `subset_int_cur` states its interval and cache on the parameter of the
    // curve it trims.
    let SubsetLowering {
        ir: lowered,
        unlowered,
    } = lower_subset_curves(target, |_| true);
    let configuration_source = design::configurations::Source::new(ctx, target)?;
    let mut reduction = Reduction::new(ctx, lowered.as_ref(), missing_states);
    reduction.reduce_unlowered_subsets(unlowered);
    reduction.prepare()?;
    let (staged, mut coverage, design_losses, restated_parameters) = loop {
        let mut staged = std::io::Cursor::new(Vec::new());
        let form = AttemptForm {
            write_design: reduction.writes_design(),
            write_neutral: reduction.writes_neutral_design(),
            missing_states,
            fallback: reduction.fallback(),
            dropped: reduction.dropped(),
            rebased: rebased.as_ref(),
            configuration_source: &configuration_source,
        };
        match attempt(ctx, reduction.ir(), &form, &mut staged) {
            Ok(Attempted {
                coverage,
                losses,
                restated_parameters,
            }) => break (staged, coverage, losses, restated_parameters),
            Err(failure) => {
                reduction.degrade(failure, |target, stage| writes_alone(ctx, target, stage))?;
            }
        }
    };
    if reduction.drops_neutral_design() {
        coverage.design = design::DROPPED;
    }
    let sketch_edits = if coverage.design.sketch_entities == ArenaDisposition::Omitted
        && (!target.design.sketches.is_empty()
            || !target.design.sketch_entities.is_empty()
            || !target.design.sketch_constraints.is_empty())
    {
        unwritten_sketch_edits(ctx, target)?
    } else {
        Vec::new()
    };
    writer.write_all(staged.get_ref())?;
    let geometry_true = missing_states == MissingStateForm::HistoryTrue
        && reduction.drops_neutral_design()
        && !reduction.ir().geometry.bodies.is_empty()
        && design::plan(
            reduction.ir(),
            MissingStateForm::HistoryTrue,
            &design::Fallback::default(),
        )
        .ok()
        .flatten()
        .is_some_and(|design| design.rolls_back());
    reduction.finish_configurations(matches!(
        coverage.configurations,
        ArenaDisposition::Written | ArenaDisposition::Reported
    ));
    reduction.declare_regenerated_parameters(restated_parameters.as_ref());
    let (mut losses, native) = reduction.finish();
    losses.extend(sketch_edits);
    losses.extend(staged_loss);
    losses.extend(rebased.iter().flat_map(|rebased| rebased.losses.clone()));
    losses.extend(design_losses);
    Ok(Generated {
        coverage,
        native,
        losses,
        geometry_true,
    })
}

fn unwritten_sketch_edits(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
) -> Result<Vec<LossNote>, CodecError> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SketchPlane, SketchRelation};
    use cadmpeg_ir::design::projection::sketch::{planar_curve, stored_frame};
    use cadmpeg_ir::schema::EntityKind;

    let Some(native) = f3d_native(ctx, target)? else {
        return Ok(Vec::new());
    };
    let mut projected = crate::design::sketch_project::project_sketch_design(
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
    if let Some(design) = &native_design {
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
            return (native_design.is_some() && sketch.native_ref.is_none())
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
        if let Some(design) = &native_design {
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
            None => native_design.is_some() && entity.native_ref.is_none(),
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
            let added = native_design.is_some()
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

/// Whether `stage` writes `target` (one body of the document, or the
/// document) on its own without native records: with the carrier metadata
/// only those records carry cleared, as the reduction clears it once they are
/// dropped.
fn writes_alone(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    stage: Stage,
) -> bool {
    let target = reduce::without_native_carrier_metadata(target);
    let native = crate::native::F3dNative::default();
    match stage {
        Stage::Brep => {
            let attributes = attributes::AttributeIndex::new(&target, &native);
            encode_brep(ctx, &target, &native, &attributes).is_ok()
        }
        Stage::Design | Stage::NeutralDesign | Stage::Archive => attempt(
            ctx,
            &target,
            &AttemptForm {
                write_design: false,
                write_neutral: false,
                missing_states: MissingStateForm::GeometryTrue,
                fallback: &design::Fallback::default(),
                dropped: &DroppedRecords::default(),
                rebased: None,
                configuration_source: &design::configurations::Source::default(),
            },
            &mut std::io::Cursor::new(Vec::new()),
        )
        .is_ok(),
    }
}

fn encode_brep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    native: &crate::native::F3dNative,
    attributes: &attributes::AttributeIndex<'_>,
) -> Result<Vec<u8>, CodecError> {
    validate_source_less_procedural_carriers(target)?;
    validate_source_less_topology_tolerances(target, native)?;
    validate_source_less_auxiliary_geometry(target)?;
    encode_smbh(target, native, attributes, ctx)
}

/// The parts of the document one [`attempt`] writes.
struct AttemptForm<'a> {
    /// Whether the native Design records are written.
    write_design: bool,
    /// Whether the design scope is written, in the form `missing_states`
    /// names.
    write_neutral: bool,
    missing_states: MissingStateForm,
    /// The parts of the design scope's form dropped after a failure.
    fallback: &'a design::Fallback,
    /// The keys of the dropped records, which no written record names.
    dropped: &'a DroppedRecords,
    /// The parameters whose own expression and value the document takes
    /// from the active configuration of their scope.
    rebased: Option<&'a Rebased>,
    configuration_source: &'a design::configurations::Source,
}

/// Write `target` once in `form`. A failure names the stage that failed.
fn attempt(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    form: &AttemptForm<'_>,
    staged: &mut Cursor<Vec<u8>>,
) -> Result<Attempted, Failure> {
    let &AttemptForm {
        write_design,
        write_neutral,
        missing_states,
        fallback,
        dropped,
        rebased,
        configuration_source,
    } = form;
    #[cfg(test)]
    if let Some(error) = write_neutral.then(design::requested_test_failure).flatten() {
        return Err(Failure::neutral_design(error));
    }
    let mut neutral = if write_neutral {
        design::plan(target, missing_states, fallback).map_err(Failure::neutral_design)?
    } else {
        None
    };
    // On the design scope's path no native record is written, so a Design
    // stream failure is the scope's.
    let design_failure: fn(CodecError) -> Failure = if neutral.is_some() {
        Failure::neutral_design
    } else {
        Failure::design
    };
    let loaded_native = f3d_native(ctx, target).map_err(Failure::design)?;
    let has_native = loaded_native.is_some();
    let mut native = loaded_native.unwrap_or_default();
    // A record index that a written record still holds names that record.
    let held = typed_sketch_indices(&native);
    let gone = dropped
        .sketch_records
        .difference(&held)
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    for header in &mut native.design_entity_headers {
        if let Some(list) = header.sketch_references_mut() {
            list.references
                .retain(|reference| !gone.contains(&reference.value));
            if list
                .record_reference
                .is_some_and(|index| gone.contains(&index))
            {
                list.record_reference = None;
            }
        }
    }
    let stamped = neutral
        .as_ref()
        .is_some_and(design::NeutralDesign::has_bodies);
    let timeline = neutral
        .as_ref()
        .is_some_and(design::NeutralDesign::writes_timeline);
    // The history-true design whose state at the timeline marker holds no
    // body writes no B-rep stream.
    let body_less = timeline && !stamped;
    if let Some(neutral) = neutral.as_mut() {
        let mark = StampMark::of(&native);
        neutral
            .stamp(&mut native)
            .map_err(Failure::neutral_design)?;
        if let Some(unwritable) = replaced_by_stamp(&native, mark) {
            return Err(Failure::unwritable(Stage::NeutralDesign, unwritable));
        }
    }
    let attributes = attributes::AttributeIndex::new(target, &native);
    // A Base Feature design keys its history stream's bodies, and the body
    // visibilities that name them, from `0`.
    let attributes = if stamped {
        attributes.with_body_keys(target, |ordinal| ordinal)
    } else {
        attributes
    };
    if has_native {
        if let Some(unwritable) = unwritable_link_records(target, &native)
            .or_else(|| shared_body_visibilities(&native))
            .or_else(|| body_members_naming(&native, &dropped.body_entities))
            .or_else(|| {
                write_design
                    .then(|| sketch_curve_links_naming(&native, dropped))
                    .flatten()
            })
        {
            return Err(Failure::unwritable(Stage::Design, unwritable));
        }
        validate_source_less_design_links(target, &native).map_err(Failure::design)?;
    }
    let brep = if body_less {
        Ok(Vec::new())
    } else {
        if let Some(unwritable) = unwritable_tolerant_coedges(target, &native)
            .or_else(|| unwritable_tolerant_tails(target, &native))
        {
            return Err(Failure::unwritable(Stage::Brep, unwritable));
        }
        encode_brep(ctx, target, &native, &attributes)
    };
    let smbh = match brep {
        Ok(smbh) => smbh,
        // The design scope's names fail the B-rep stream when it writes
        // without them.
        Err(error) if stamped && writes_alone(ctx, target, Stage::Brep) => {
            return Err(Failure::neutral_design(error));
        }
        Err(error) => return Err(Failure::brep(error)),
    };
    let (smbh, history_notes) = match neutral.as_ref().filter(|_| stamped) {
        Some(neutral) => {
            let states = neutral
                .history_states(target)
                .map_err(|missing| Failure::history(missing.error, Some(missing.feature)))?;
            design::history::with_insertion_history(&smbh, &states)
                .map_err(|error| Failure::history(error, None))?
        }
        None => (smbh, Vec::new()),
    };
    let projected = if write_design {
        if let Some(unwritable) = unowned_sketch_records(&native)
            .or_else(|| sketch_records_naming(&native, &gone))
            .or_else(|| unwritable_sketch_records(&native))
            .or_else(|| shadowing_record_headers(&native))
            .or_else(|| unreachable_record_headers(&native))
        {
            return Err(Failure::unwritable(Stage::Design, unwritable));
        }
        let native_design = || {
            validate_source_less_history_graph(target, &native)?;
            let projected = design::parameters::native_projection(ctx, &native)?;
            validate_source_less_design_ownership(&native)?;
            validate_source_less_recipes(&native)?;
            Ok(projected)
        };
        Some(native_design().map_err(Failure::design)?)
    } else {
        None
    };
    let projected_model = projected
        .as_ref()
        .filter(|_| !target.model.omitted_arenas_held());
    let mut stated_parameters = Cow::Borrowed(
        projected_model.map_or(target.model.parameters.as_slice(), |projected| {
            projected.parameters.as_slice()
        }),
    );
    if let Some(rebased) = rebased.filter(|_| projected.is_some()) {
        let parameters = stated_parameters.to_mut();
        if projected_model.is_some() {
            rebased.apply(parameters);
        }
        // A rebased parameter also keeps the name stated by its design scope.
        let names = target
            .design
            .parameters
            .iter()
            .filter(|parameter| rebased.parameters.contains_key(&parameter.id))
            .filter_map(|parameter| Some((&parameter.id, parameter.name.as_ref()?)))
            .collect::<BTreeMap<_, _>>();
        for parameter in parameters {
            if let Some(name) = names
                .get(&parameter.id)
                .filter(|name| parameter.name != name.as_str())
            {
                parameter.name = name.to_string();
            }
        }
    }
    let mut native_parameters = projected
        .as_ref()
        .map(|projected| {
            design::parameters::native_or_neutral(
                ctx,
                target,
                &native,
                &stated_parameters,
                &projected.parameters,
            )
        })
        .transpose()
        .map_err(Failure::design)?;
    let selection = if neutral.is_some() {
        BodySelection::Every
    } else {
        BodySelection::Stated
    };
    let mut design_registry = GeneratedDesignRegistry::new(target, &native, &attributes, selection)
        .map_err(design_failure)?;
    let unstated_visibility = cadmpeg_ir::codec::write::value_unwritable(
        "F3D",
        "writes these bodies as visible: the source did not record their visibility",
        std::mem::take(&mut design_registry.guessed_visible),
    );
    let member_runs = write_design
        .then(|| records::member_run_loss(&native))
        .flatten();
    if let Some(mut design) = if timeline { neutral.take() } else { None } {
        let snapshot = if body_less {
            None
        } else {
            Some(snapshot_stream(ctx, target, &native).map_err(Failure::neutral_design)?)
        };
        let (members, configurations) = design
            .archive(
                ctx,
                target,
                configuration_source,
                rebased,
                snapshot.as_deref().map(|snapshot| (&*smbh, snapshot)),
            )
            .map_err(Failure::records)?;
        write_archive(
            &mut *staged,
            &ArchiveEntries::BaseFeature { members: &members },
        )
        .map_err(Failure::archive)?;
        let mut configuration_losses = Vec::new();
        if let Some(destination) = configurations.destination {
            destination.read_back(
                ctx.policy(),
                staged.get_ref(),
                &configurations.expected,
                &configurations.expected.model.parameters,
                &[],
                &mut configuration_losses,
            );
        }
        let mut coverage = coverage(
            false,
            ArenaDisposition::Reported,
            true,
            ArenaDisposition::Reported,
        );
        coverage.configurations = ArenaDisposition::Reported;
        coverage.design.configurations = ArenaDisposition::Reported;
        // The written `Sketch` items carry the design's sketches; the plan
        // charges each sketch, entity and relation it does not write.
        if design.writes_sketches() {
            coverage.design.sketches = ArenaDisposition::Reported;
            coverage.design.sketch_entities = ArenaDisposition::Reported;
            coverage.design.sketch_constraints = ArenaDisposition::Reported;
        }
        if design.restates_evaluations() {
            coverage.design.evaluations = ArenaDisposition::Reported;
        }
        let restated_parameters = Some(design.restated_parameters());
        let mut losses = appearance_losses(target);
        losses.extend(configuration_losses);
        losses.extend(design.into_losses());
        losses.extend(history_notes);
        if body_less {
            omit_geometry(&mut coverage);
            losses.push(crate::loss::F3dLossCode::WriterGeometryOmitted.note(format!(
                "the history-true design holds no body at its timeline marker, so the archive stores no B-rep stream and these geometry records were not written: {}",
                reduce::geometry_records_by_arena(&target.geometry).join("; ")
            )));
            return Ok(Attempted {
                coverage,
                losses,
                restated_parameters,
            });
        }
        losses.extend(unstated_visibility);
        losses.extend(cadmpeg_ir::codec::write::value_unwritable(
            "F3D",
            "writes these bodies as visible: the written Design records hold no body visibility",
            target
                .geometry
                .bodies
                .iter()
                .filter(|body| body.visible == Some(false))
                .map(|body| body.id.to_string()),
        ));
        return Ok(Attempted {
            coverage,
            losses,
            restated_parameters,
        });
    }
    let mut neutral_records = None;
    let parameter_records = match (neutral.as_mut(), native_parameters.as_mut()) {
        (Some(neutral), _) => {
            let (parameter_records, records) = neutral
                .records(&mut design_registry)
                .map_err(Failure::neutral_design)?;
            neutral_records = Some(records);
            parameter_records
        }
        (None, Some(source)) => {
            design::parameters::encode(source, &mut design_registry).map_err(Failure::design)?
        }
        (None, None) => records::ParameterRecords::default(),
    };
    let mut configurations = Vec::new();
    let mut renamed = BTreeMap::<EntryNameFault, Vec<String>>::new();
    let mut root = None;
    let mut table_losses = Vec::new();
    let mut destination = None;
    if write_design {
        let mut targets = configuration_targets(target, &native);
        targets.neutral_parameters = &stated_parameters;
        if let Some(projected) = projected_model {
            targets.neutral_features = &projected.features;
        }
        let destinations = match &native_parameters {
            Some(design::parameters::ParameterSource::Native(parameters)) => {
                parameters.destinations(&native)
            }
            Some(design::parameters::ParameterSource::Neutral(plan)) => {
                plan.destinations(&parameter_records.indices)
            }
            None => BTreeMap::new(),
        };
        let decoded = decoded_configurations(&native.design_configurations, &targets)
            .map_err(Failure::design)?;
        let mut stated = configuration_table::stated_rows(
            target,
            &decoded.configurations,
            &targets,
            &rebased
                .map(|rebased| rebased.parameters.keys().cloned().collect())
                .unwrap_or_default(),
            ActiveRows::Design,
            &mut table_losses,
        );
        if matches!(
            &native_parameters,
            Some(design::parameters::ParameterSource::Neutral(_))
        ) {
            stated.place_expressions(
                target,
                targets.neutral_parameters,
                &destinations,
                &mut table_losses,
            );
        }
        let part_numbers = std::mem::take(&mut stated.part_numbers);
        let (written, plan) = configuration_table::generated(
            target,
            &native.design_configurations,
            &decoded,
            &stated,
            &targets,
            Some(&destinations),
            &mut table_losses,
        )
        .map_err(Failure::design)?;
        let names = configuration_entry_names(&written.documents);
        let mut placed = Vec::with_capacity(names.len());
        for (index, (configuration, (name, fault))) in
            written.documents.iter().zip(names).enumerate()
        {
            let payload = plan.payload(index, configuration);
            if let Some(fault) = fault {
                renamed.entry(fault).or_default().push(format!(
                    "{} from {} to {name}",
                    configuration.id(),
                    configuration.entry_name()
                ));
            }
            placed.push(
                crate::records::configuration::DesignConfiguration::try_new(
                    name,
                    configuration.kind(),
                    payload.into_owned(),
                )
                .map_err(Failure::design)?,
            );
        }
        let planned = configuration_table::read_back::Destination::synthesized(
            written,
            placed,
            &plan,
            part_numbers,
            &destinations,
            design::root_scope(target).map(|scope| scope.definition.clone()),
            DESIGN_BULK,
        )
        .map_err(Failure::design)?;
        for document in &*planned.documents {
            let name = document.entry_name();
            let bytes = crate::records::configuration::encode_configuration_payload(
                name,
                document.payload(),
            )
            .map_err(Failure::design)?;
            configurations.push((name.clone(), bytes));
        }
        destination = Some(planned);
        root = Some(plan);
    }
    let mut configuration_losses = table_losses;
    configuration_losses.extend(renamed.into_iter().filter_map(|(fault, entries)| {
        cadmpeg_ir::codec::write::value_unwritable("F3D", &fault.reason(), entries)
    }));
    let mut design_bulk = encode_design_bulkstream(
        target,
        &native,
        &design_registry,
        parameter_records,
        neutral_records.as_ref(),
    )
    .map_err(design_failure)?;
    if let Some(root) = root {
        configuration_losses.extend(
            root.write(&mut design_registry, &mut design_bulk)
                .map_err(design_failure)?,
        );
    }
    // The MetaStream indexes the records of its sibling BulkStream, so the
    // segment holds both files.
    if !design_registry.types.is_empty() {
        design_bulk.get_or_insert_with(Default::default);
    }
    let meta_stream =
        encode_design_metastream(&design_registry, design_bulk.as_ref()).map_err(design_failure)?;
    let proteins = target
        .model
        .appearances
        .iter()
        .map(crate::materials::encode_protein)
        .collect::<Result<Vec<_>, _>>()
        .map_err(Failure::design)?;
    write_archive(
        &mut *staged,
        &ArchiveEntries::Generated {
            smbh: &smbh,
            configurations: &configurations,
            design_bulk: design_bulk
                .as_ref()
                .map(|bulk_stream| bulk_stream.bytes.as_slice()),
            meta_stream: meta_stream.as_deref(),
            proteins: &proteins,
        },
    )
    .map_err(Failure::archive)?;
    if let Some(destination) = destination {
        destination.read_back(
            ctx.policy(),
            staged.get_ref(),
            target,
            &stated_parameters,
            &native.design_parameter_scopes,
            &mut configuration_losses,
        );
    }
    let mut native_losses = Vec::new();
    let parameters = match native_parameters {
        Some(design::parameters::ParameterSource::Native(parameters)) => {
            native_losses = parameters.into_losses();
            ArenaDisposition::Written
        }
        Some(design::parameters::ParameterSource::Neutral(plan)) => {
            let restated_parameters = Some(plan.restated());
            let mut losses = plan.into_losses();
            losses.extend(unstated_visibility);
            losses.extend(member_runs);
            losses.extend(configuration_losses);
            return Ok(Attempted {
                coverage: coverage(
                    write_design,
                    ArenaDisposition::Reported,
                    false,
                    ArenaDisposition::Written,
                ),
                losses,
                restated_parameters,
            });
        }
        None if neutral.is_some() => ArenaDisposition::Reported,
        None => ArenaDisposition::Dropped,
    };
    let written = neutral.is_some();
    let restated_parameters = neutral
        .as_ref()
        .map(design::NeutralDesign::restated_parameters);
    let mut losses = neutral.map_or_else(Vec::new, design::NeutralDesign::into_losses);
    losses.extend(native_losses);
    losses.extend(unstated_visibility);
    losses.extend(member_runs);
    losses.extend(configuration_losses);
    Ok(Attempted {
        coverage: coverage(write_design, parameters, written, ArenaDisposition::Written),
        losses,
        restated_parameters,
    })
}

/// What one attempt wrote: the arena coverage, the losses of the design
/// scope's records, and, where it regenerated the native parameter records
/// from the neutral parameters, the ids of those the written records
/// restate.
struct Attempted {
    coverage: ArenaDispositions,
    losses: Vec<LossNote>,
    restated_parameters: Option<std::collections::BTreeSet<cadmpeg_ir::features::ParameterId>>,
}

/// The snapshot stream of a Base Feature design: the B-rep stream of
/// `target` whose bodies carry no name and the ASM body key `-1`.
fn snapshot_stream(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    target: &CadIr,
    native: &crate::native::F3dNative,
) -> Result<Vec<u8>, CodecError> {
    let mut unnamed = native.clone();
    unnamed.persistent_design_links.retain(|link| {
        !matches!(
            link.target,
            cadmpeg_ir::attributes::AttributeTarget::Body(_)
        )
    });
    let attributes =
        attributes::AttributeIndex::new(target, &unnamed).with_body_keys(target, |_| -1);
    design::history::snapshot(&encode_brep(ctx, target, &unnamed, &attributes)?)
}

/// The losses of the appearances of a Base Feature archive, whose Protein
/// package is the design's own.
fn appearance_losses(target: &CadIr) -> Vec<LossNote> {
    reduce::named_loss(
        crate::loss::F3dLossCode::WriterAppearanceOmitted,
        "appearance",
        "the written design stores the one Protein package its asset manager names",
        target
            .model
            .appearances
            .iter()
            .map(|appearance| appearance.id.to_string()),
    )
    .into_iter()
    .collect()
}

/// The folder of the design asset that holds its configuration documents.
const CONFIGURATION_FOLDER: &str = "DesignConfigurationTable.BlobParts";
/// The largest value of a ZIP u16 length field.
const ZIP_U16_FIELD_MAX: usize = 0xFFFF;
/// The fixed fields of a ZIP local file header, its signature included.
const ZIP_LOCAL_HEADER_BYTES: usize = 30;
/// The longest entry name the archive writer accepts: the `zip` crate
/// writes a local header and its name only when together they are less
/// than the u16 maximum.
const ENTRY_NAME_LIMIT: usize = ZIP_U16_FIELD_MAX - 1 - ZIP_LOCAL_HEADER_BYTES;

/// Why a configuration document is written under another entry name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EntryNameFault {
    /// The name is longer than a ZIP local header holds.
    ContainerWidth,
    /// The name is outside the folder of the written design asset.
    OutsideDesign,
    /// An earlier configuration document has the same name.
    Repeated,
}

impl EntryNameFault {
    fn reason(self) -> String {
        match self {
            Self::ContainerWidth => format!(
                "writes these configuration documents under other entry names: the ZIP \
                 container holds an entry name and its {ZIP_LOCAL_HEADER_BYTES}-byte local \
                 header in fewer than {ZIP_U16_FIELD_MAX} bytes, the maximum of its u16 length \
                 field, so a name is at most {ENTRY_NAME_LIMIT} bytes"
            ),
            Self::OutsideDesign => "writes these configuration documents under other entry \
                 names: the written archive holds one design asset, and an entry outside its \
                 folder is not a document of that asset"
                .to_owned(),
            Self::Repeated => "writes these configuration documents under other entry names: \
                 Fusion reads a repeated configuration entry name as invalid"
                .to_owned(),
        }
    }
}

/// The entry name each configuration document is written under, with the
/// fault of its own name where that differs: its own name where the
/// container holds it in the design folder as the first of its spelling,
/// and otherwise a free name in the design's configuration folder that keeps
/// its base name where it can.
fn configuration_entry_names(
    configurations: &[crate::records::configuration::DesignConfiguration],
) -> Vec<(String, Option<EntryNameFault>)> {
    use crate::records::configuration::DesignConfigurationKind;
    let mut taken = BTreeSet::new();
    let faults = configurations
        .iter()
        .map(|configuration| {
            let name = configuration.entry_name();
            entry_name_fault(name)
                .or_else(|| (!taken.insert(name.clone())).then_some(EntryNameFault::Repeated))
        })
        .collect::<Vec<_>>();
    let mut ordinal = 0usize;
    configurations
        .iter()
        .zip(faults)
        .map(|(configuration, fault)| {
            let Some(fault) = fault else {
                return (configuration.entry_name().clone(), None);
            };
            let base = configuration
                .entry_name()
                .rsplit('/')
                .next()
                .unwrap_or_default();
            let named = format!("{DESIGN_FOLDER}/{CONFIGURATION_FOLDER}/{base}");
            if entry_name_fault(&named).is_none() && taken.insert(named.clone()) {
                return (named, Some(fault));
            }
            let (stem, extension) = match configuration.kind() {
                DesignConfigurationKind::Table => ("DesignConfigurationTable", "dsgcfg"),
                DesignConfigurationKind::Rule => ("DesignConfigurationRule", "dsgcfgrule"),
            };
            loop {
                ordinal += 1;
                let numbered =
                    format!("{DESIGN_FOLDER}/{CONFIGURATION_FOLDER}/{stem}.{ordinal}.{extension}");
                if taken.insert(numbered.clone()) {
                    return (numbered, Some(fault));
                }
            }
        })
        .collect()
}

/// Why `name` cannot be written as an entry of the design asset, apart from
/// a repeat.
fn entry_name_fault(name: &str) -> Option<EntryNameFault> {
    if name.len() > ENTRY_NAME_LIMIT {
        Some(EntryNameFault::ContainerWidth)
    } else if name
        .strip_prefix(DESIGN_FOLDER)
        .and_then(|path| path.strip_prefix('/'))
        .is_none_or(str::is_empty)
    {
        Some(EntryNameFault::OutsideDesign)
    } else {
        None
    }
}

/// The members of a written archive.
enum ArchiveEntries<'a> {
    /// The generic form: the history stream, the configurations, one Design
    /// segment and one Protein package per appearance.
    Generated {
        smbh: &'a [u8],
        configurations: &'a [(String, Vec<u8>)],
        design_bulk: Option<&'a [u8]>,
        meta_stream: Option<&'a [u8]>,
        proteins: &'a [Vec<u8>],
    },
    /// A Base Feature design: the members of the design folder.
    BaseFeature { members: &'a [(String, Vec<u8>)] },
}

fn write_archive<W: Write + Seek>(
    staged: W,
    entries: &ArchiveEntries<'_>,
) -> Result<(), CodecError> {
    let mut archive = zip::ZipWriter::new(staged);
    let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    // A name ending in `/` is a directory entry.
    let mut entry = |name: String, bytes: &[u8]| -> Result<(), CodecError> {
        let created = if name.ends_with('/') {
            archive.add_directory(name.as_str(), options)
        } else {
            archive.start_file(name.as_str(), options)
        };
        created.map_err(|error| {
            CodecError::malformed(format_args!("cannot create F3D entry {name}: {error}"))
        })?;
        archive.write_all(bytes)?;
        Ok(())
    };
    entry("Manifest.dat".into(), &manifest::generated_top_level()?)?;
    entry("Properties.dat".into(), &0u32.to_le_bytes())?;
    entry(
        format!("{DESIGN_FOLDER}/Manifest.dat"),
        &manifest::generated_design_asset()?,
    )?;
    match entries {
        ArchiveEntries::Generated {
            smbh,
            configurations,
            design_bulk,
            meta_stream,
            proteins,
        } => {
            entry(
                format!("{DESIGN_FOLDER}/Breps.BlobParts/BREP.generated.smbh"),
                smbh,
            )?;
            for (name, payload) in *configurations {
                entry(name.clone(), payload)?;
            }
            if let Some(bulk_stream) = design_bulk {
                entry(DESIGN_BULK.to_owned(), bulk_stream)?;
            }
            if let Some(meta_stream) = meta_stream {
                entry(
                    format!("{DESIGN_FOLDER}/Design1/MetaStream.dat"),
                    meta_stream,
                )?;
            }
            for (ordinal, protein) in proteins.iter().enumerate() {
                entry(
                    format!(
                        "{DESIGN_FOLDER}/ProteinAssets.BlobParts/ProteinAsset.{ordinal}.protein"
                    ),
                    protein,
                )?;
            }
        }
        ArchiveEntries::BaseFeature { members } => {
            for (name, payload) in *members {
                entry(format!("{DESIGN_FOLDER}/{name}"), payload)?;
            }
        }
    }
    archive.finish().map_err(|error| {
        CodecError::malformed(format_args!("cannot finish F3D archive: {error}"))
    })?;
    Ok(())
}

/// Mark every geometry arena of `coverage` reported: the design writes no
/// B-rep stream.
fn omit_geometry(coverage: &mut ArenaDispositions) {
    for arena in [
        &mut coverage.bodies,
        &mut coverage.regions,
        &mut coverage.shells,
        &mut coverage.faces,
        &mut coverage.loops,
        &mut coverage.coedges,
        &mut coverage.edges,
        &mut coverage.vertices,
        &mut coverage.points,
        &mut coverage.surfaces,
        &mut coverage.curves,
        &mut coverage.pcurves,
        &mut coverage.procedural_surfaces,
        &mut coverage.procedural_curves,
    ] {
        *arena = ArenaDisposition::Reported;
    }
}

/// What [`write_new`] does with each model arena.
/// `subds`, assets, tessellations and assembly joints are `Dropped`: the
/// reduction removes them and charges a loss naming each. Configurations use
/// the native Design writer or the timeline's table writer, which reports
/// each value it cannot carry. `parameters` states what the attempt did with the neutral
/// parameters. Where the root definition's design scope is written
/// (`neutral`), its scopes, containers, features and parameters are
/// `Reported`: the design module charges a loss for each record it does not
/// write. Sketches and the remaining design arenas are not represented.
fn coverage(
    write_design: bool,
    parameters: ArenaDisposition,
    neutral: bool,
    appearances: ArenaDisposition,
) -> ArenaDispositions {
    use ArenaDisposition::{Dropped, Ignored, Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Written,
        regions: Written,
        shells: Written,
        faces: Written,
        loops: Written,
        coedges: Written,
        edges: Written,
        vertices: Written,
        points: Written,
        surfaces: Written,
        curves: Written,
        subds: Dropped,
        pcurves: Written,
        procedural_surfaces: Written,
        procedural_curves: Written,
        assets: Dropped,
        features: Omitted,
        feature_input_topologies: Omitted,
        feature_result_topologies: Omitted,
        configurations: if write_design { Written } else { Dropped },
        parameters,
        sketches: Omitted,
        sketch_entities: Omitted,
        sketch_constraints: Omitted,
        spatial_sketches: Omitted,
        spatial_sketch_entities: Omitted,
        spatial_sketch_constraints: Omitted,
        spreadsheets: Omitted,
        product_definitions: Omitted,
        occurrences: Omitted,
        assembly_joints: Dropped,
        drawings: Omitted,
        semantic_annotations: Omitted,
        presentation_documents: Omitted,
        view_presentations: Omitted,
        tessellations: Dropped,
        point_clouds: Omitted,
        history_bodies: Ignored,
        appearances,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: if neutral {
            cadmpeg_ir::codec::write::DesignArenaDispositions {
                scopes: Reported,
                containers: Reported,
                features: Reported,
                parameters: Reported,
                evaluations: Dropped,
                ..cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted)
            }
        } else {
            cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted)
        },
    }
}
