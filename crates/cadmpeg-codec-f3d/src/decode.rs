// SPDX-License-Identifier: Apache-2.0
//! Assemble a `.f3d` archive into a [`CadIr`] document and [`DecodeBody`].
//!
//! [`crate::container`] scans the ZIP, reads ASM headers, finds the history
//! boundary. This module resolves Design body-to-blob bindings, frames every
//! referenced B-rep with [`cadmpeg_asm::sab`], builds topology and geometry through
//! [`crate::brep`], then
//! adds design, sketch, history, ACT, and appearance data.
//!
//! A framing failure or a stream without decoded geometry produces a
//! metadata-only document. The report marks geometry and topology as blocking,
//! and retained source data remains available for native replay.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(
    test,
    allow(clippy::default_trait_access, clippy::field_reassign_with_default)
)]
mod act_roles;
mod cam;

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_core::collections::insert_agreeing;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::parallelism::Schedule;

use cadmpeg_ir::annotations::{ProvenanceBatch, StreamHandle};
use cadmpeg_ir::native::NativeToken;

use cadmpeg_core::container::ContainerRole;

use cadmpeg_asm::brep::annotations::{annotate, AnnotationRecord};
use cadmpeg_asm::brep::loss::{settle_losses, AsmLoss, KindCounts};
use cadmpeg_asm::brep::transfer::{transfer_typed, AsmTransferRemainder};
use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};

use crate::brep::{self, Brep};
use crate::container::{self, BrepFacts, ContainerScan, KernelFraming};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use crate::materials;
use crate::xref::{DocumentKind, DocumentType};
use crate::xref_compose::insertion_frame::InsertionFrames;
use cadmpeg_asm::kernel_header::BinaryHeader;
use cadmpeg_asm::sab;
use cadmpeg_asm::stream_error::StreamFailure;
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;
use cadmpeg_f3d_native::records::parameters::{
    is_feature_input_source_kind, DesignParameter, DesignParameterKind,
};

fn index_selected_body_key(
    index: &mut std::collections::HashMap<String, std::collections::HashSet<u64>>,
    blob_name: &str,
    body_key: u64,
) {
    if let Some(keys) = index.get_mut(blob_name) {
        keys.insert(body_key);
        return;
    }

    let name = blob_name.to_owned();
    let mut keys = std::collections::HashSet::new();
    keys.insert(body_key);
    index.insert(name, keys);
}

fn names_past_bodies_only(
    bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    entry: &str,
) -> bool {
    let blob = entry.rsplit('/').next().unwrap_or(entry);
    let mut pairs = bindings
        .iter()
        .filter(|binding| binding.blob_name() == blob)
        .peekable();
    pairs.peek().is_some() && pairs.all(|binding| binding.history_only)
}

fn body_visibility_for<'m>(
    index: &'m std::collections::HashMap<
        (String, u64),
        crate::design::decode::body::DecodedBodyVisibility,
    >,
    blob_name: &str,
    body_key: u64,
) -> Option<&'m crate::design::decode::body::DecodedBodyVisibility> {
    let name = blob_name.to_string();
    index.get(&(name, body_key))
}

fn join_text_brep_names(scan: &ContainerScan<'_>) -> String {
    let mut joined = String::new();
    for (index, name) in container::text_brep_names(scan).enumerate() {
        if index != 0 {
            joined.push_str("`, `");
        }
        joined.push_str(name);
    }
    joined
}

fn container_only_dimension_parameters(
    native: &F3dNative,
) -> std::collections::HashSet<cadmpeg_ir::design::ids::ParameterId> {
    let container_only = crate::design::dimensions::container_only_dimension_companions(
        &native.design_dimension_locus_pairs,
        &native.design_dimension_null_locus_pairs,
        &native.design_dimension_annotation_frames,
        &native.design_dimension_locus_groups,
        &native.design_dimension_recipe_records,
    );
    if container_only.is_empty() {
        return std::collections::HashSet::new();
    }
    let mut dimensions = std::collections::HashMap::new();
    for parameter in &native.design_parameters {
        if parameter.kind()
            == cadmpeg_f3d_native::records::parameters::DesignParameterKind::Dimension
        {
            let stream = cadmpeg_f3d_native::ids::native_stream(&parameter.id)
                .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
            cadmpeg_core::decode::insert_unique(
                &mut dimensions,
                (stream, parameter.record_index),
                parameter,
            );
        }
    }
    let mut parameters_by_id = std::collections::HashSet::new();
    for owner in &native.design_parameter_owners {
        let stream = cadmpeg_f3d_native::ids::native_stream(owner.id())
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        if !container_only.contains(&(stream, owner.companion_record_index())) {
            continue;
        }
        if let Some(&Some(parameter)) = dimensions.get(&(stream, owner.parameter_record_index())) {
            let id = crate::record_ids::neutral_parameter_id(parameter);
            parameters_by_id.insert(id);
        }
    }
    parameters_by_id
}

struct DimensionCompanionSources<'a> {
    parameters: &'a [cadmpeg_f3d_native::records::parameters::DesignParameter],
    owners: &'a [cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
    companions: &'a [cadmpeg_f3d_native::records::parameters::DesignParameterCompanion],
    locus_pairs: &'a cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionLocusPairs,
    annotation_frames:
        &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame],
    locus_groups: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusGroup],
    null_locus_pairs:
        &'a cadmpeg_f3d_native::records::dimension_locus_arenas::DesignDimensionNullLocusPairs,
    recipe_records: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionRecipeRecord],
}

impl<'a> DimensionCompanionSources<'a> {
    fn new(prereqs: &'a prereqs::ProductPrereqs, design: &'a design_intent::DesignNative) -> Self {
        Self {
            parameters: &prereqs.design_parameters,
            owners: &prereqs.design_parameter_owners,
            companions: &design.design_parameter_companions,
            locus_pairs: &design.design_dimension_locus_pairs,
            annotation_frames: &design.design_dimension_annotation_frames,
            locus_groups: &design.design_dimension_locus_groups,
            null_locus_pairs: &design.design_dimension_null_locus_pairs,
            recipe_records: &design.design_dimension_recipe_records,
        }
    }
}

fn unresolved_dimension_companions(
    sources: &DimensionCompanionSources<'_>,
    sketches: &crate::design::sketches::Sketches,
) -> NamedRecords {
    use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

    let mut parameters = FastMap::default();

    for parameter in sources.parameters {
        parameters.insert(
            (
                cadmpeg_f3d_native::ids::native_stream(&parameter.id)
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM),
                parameter.record_index,
            ),
            parameter.kind(),
        );
    }
    let mut dimension_owners = FastSet::default();
    for owner in sources.owners {
        let stream = cadmpeg_f3d_native::ids::native_stream(owner.id())
            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
        if parameters.get(&(stream, owner.parameter_record_index()))
            == Some(&cadmpeg_f3d_native::records::parameters::DesignParameterKind::Dimension)
            && !dimension_owners.contains(&(stream, owner.record_index()))
        {
            dimension_owners.insert((stream, owner.record_index()));
        }
    }
    let related = sketches
        .constraints
        .iter()
        .map(|constraint| constraint.native_ref.as_deref())
        .chain(
            sketches
                .spatial_constraints
                .iter()
                .map(|constraint| constraint.native_ref.as_deref()),
        )
        .flatten()
        .collect::<FastSet<_>>();
    let mut typed = dimension_typed_companions(
        [sources.locus_pairs, sources.null_locus_pairs],
        sources.annotation_frames,
        sources.locus_groups,
        sources.recipe_records,
        true,
        |id| {
            Some(
                cadmpeg_f3d_native::ids::native_stream(id)
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM),
            )
        },
        |frame| frame.typed_paired_flag().is_none() || related.contains(frame.id.as_str()),
    );
    for constraint in &sketches.constraints {
        if !matches!(
            constraint.definition,
            crate::design::sketches::SketchConstraintDefinition::Native { .. }
        ) {
            if let Some(native_ref) = &constraint.native_ref {
                if let Some(companion) = sources
                    .companions
                    .iter()
                    .find(|companion| companion.id() == *native_ref)
                {
                    typed.insert((
                        cadmpeg_f3d_native::ids::native_stream(native_ref)
                            .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM),
                        companion.record_index(),
                    ));
                }
            }
        }
    }
    sources
        .companions
        .iter()
        .filter(|companion| {
            let stream = cadmpeg_f3d_native::ids::native_stream(companion.id())
                .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
            companion
                .payload()
                .is_some_and(|payload| payload.byte_length() > 0)
                && dimension_owners.contains(&(stream, companion.owner_record_index()))
                && !typed.contains(&(stream, companion.record_index()))
        })
        .map(cadmpeg_f3d_native::records::parameters::DesignParameterCompanion::id)
        .collect()
}

fn dimension_typed_companions<'a>(
    [locus_pairs, null_locus_pairs]: [&'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusPair];
        2],
    annotation_frames: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame],
    locus_groups: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionLocusGroup],
    recipe_records: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionRecipeRecord],
    include_pair_companion: bool,
    stream_of: impl Fn(&'a str) -> Option<&'a str>,
    allow_annotation: impl Fn(
        &'a cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame,
    ) -> bool,
) -> cadmpeg_f3d_native::history_records::fast_map::FastSet<(&'a str, u32)> {
    let mut typed = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    for pair in locus_pairs.iter().chain(null_locus_pairs) {
        if let Some(stream) = stream_of(&pair.id) {
            if include_pair_companion {
                typed.insert((stream, pair.companion_record_index));
            }
            typed.insert((stream, pair.governing_companion_record_index));
        }
    }
    for frame in annotation_frames
        .iter()
        .filter(|frame| allow_annotation(frame))
    {
        if let Some(stream) = stream_of(&frame.id) {
            typed.insert((stream, frame.governing_companion_record_index));
        }
    }
    for group in locus_groups {
        if let Some(stream) = stream_of(&group.id) {
            typed.insert((stream, group.companion_record_index));
        }
    }
    for record in recipe_records {
        if let Some(stream) = stream_of(&record.id) {
            typed.insert((stream, record.companion_record_index));
        }
    }
    typed
}

fn retain_native_arenas(
    token: NativeToken,
    native: &mut cadmpeg_ir::native::Native,
    mut keep: impl FnMut(&str, &mut Vec<cadmpeg_ir::native::NativeRecord>) -> bool,
) {
    if let Some(namespace) = native.own_get_mut(token) {
        namespace
            .arenas_mut()
            .retain(|name, records| keep(name.as_str(), records));
    }
    native.remove_if_empty(token);
}

fn report_unresolved_dimension_companions(report: &mut DecodeBody, companions: &NamedRecords) {
    push_named(
        &mut report.losses,
        F3dLossCode::DimensionCompanionUntyped,
        companions,
        "payload-bearing Design dimension companion(s) were retained without a typed locus frame.",
    );
}

fn report_unresolved_configuration_rules(
    report: &mut DecodeBody,
    configurations: &[cadmpeg_f3d_native::records::configuration::DesignConfiguration],
    unbound_roots: &NamedRecords,
) {
    push_named(
        &mut report.losses,
        F3dLossCode::ConfigurationActiveRowUnbound,
        unbound_roots,
        "Design configuration root record(s) were retained without an admitted active row of a unique table document.",
    );
    let count =
        crate::design::configurations::unresolved_configuration_member_count(configurations);
    if count != 0 {
        let documents = configurations
            .iter()
            .filter(|document| document.unknown_member_count() != 0)
            .map(cadmpeg_f3d_native::records::configuration::DesignConfiguration::id)
            .collect::<Vec<_>>();
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ConfigurationMemberUnassigned,
            format_args!(
                "{count} Design configuration JSON member(s) were retained without assigned neutral configuration semantics. Records: {}.",
                documents.iter().map(String::as_str).collect::<NamedRecords>()
            ),
        );
    }
}

fn report_untyped_material_distances(
    report: &mut DecodeBody,
    count: usize,
    textures: &NamedRecords,
) {
    if count != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::MaterialDistanceUnitUntyped,
            format_args!(
                "{count} Protein texture Distance property value(s) retain an untyped unit tag; their textures omit those distances. Records: {textures}."
            ),
        );
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DesignProjectionGaps {
    unresolved_body_bindings: NamedRecords,
    history_only_body_bindings: NamedRecords,
    assumed_reference_image_flags: NamedRecords,
    unresolved_parameter_owners: NamedRecords,
    untyped_parameter_units: NamedRecords,
    native_sketch_relations: NamedRecords,
    native_equal_ellipses: NamedRecords,
    withheld_equal_ellipse_groups: NamedRecords,
    one_operand_offset_frames: NamedRecords,
    native_dimensions: NamedRecords,
    assumed_unit_sketch_placements: NamedRecords,
    unprojected_sketch_placements: NamedRecords,
    unprojected_sketch_points: NamedRecords,
    unprojected_sketch_curves: NamedRecords,
    unprojected_sketch_surfaces: NamedRecords,
    ownerless_sketch_geometry: [usize; 3],
    unprojected_sketch_texts: NamedRecords,
    unprojected_sketch_text_styles: NamedRecords,
    unprojected_sketch_relations: NamedRecords,
    unprojected_sketch_pattern_states: NamedRecords,
    unprojected_sketch_flags: NamedRecords,
    unprojected_dimensions: NamedRecords,
    unrepaired_lost_edge_references: NamedRecords,
    unplaced_linked_scopes:
        Vec<crate::design::feature_project::reverse_normal::UnplacedLinkedScope>,
}

fn constraint_name<'a>(
    native_ref: Option<&'a str>,
    id: &'a cadmpeg_ir::design::ids::SketchConstraintId,
) -> &'a str {
    native_ref.unwrap_or_else(|| id.as_str())
}

fn design_projection_gaps(
    native: &F3dNative,
    sketches: &crate::design::sketches::Sketches,
) -> DesignProjectionGaps {
    let scope_keys = native
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&scope.id)?,
                scope.record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let item_owners = crate::design::parameters::item_owners(&native.design_feature_timelines);
    let projected_sketch_refs = sketches
        .planar
        .iter()
        .filter_map(|sketch| sketch.native_ref.as_deref())
        .chain(
            sketches
                .spatial
                .iter()
                .filter_map(|sketch| sketch.native_ref.as_deref()),
        )
        .collect::<std::collections::HashSet<_>>();
    let projected_sketches = native
        .design_sketch_placements
        .iter()
        .filter(|placement| projected_sketch_refs.contains(placement.id.as_str()))
        .filter_map(|placement| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&placement.id)?,
                placement.entity_id.suffix(),
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let sketch_owners = crate::design::parameters::sketch_owners(
        &native.design_parameter_owners,
        &native.design_dimension_annotation_frames,
    );
    let resolved_owners = native
        .design_parameter_owners
        .iter()
        .filter_map(|owner| {
            let stream = cadmpeg_f3d_native::ids::native_stream(owner.id())?;
            let item = u64::from(owner.scope_record_index());
            let named_sketch = sketch_owners.get(&(stream, owner.record_index()));
            ((owner.is_unscoped()
                && named_sketch.is_none_or(|sketch| {
                    projected_sketches.contains(&(stream, u64::from(*sketch)))
                }))
                || scope_keys.contains(&(stream, owner.scope_record_index()))
                || item_owners.contains(&(stream, item, u64::from(owner.record_index()))))
            .then_some((stream, owner.record_index()))
        })
        .collect::<std::collections::HashSet<_>>();
    let projected_constraint_refs = sketches
        .constraints
        .iter()
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .chain(
            sketches
                .spatial_constraints
                .iter()
                .filter_map(|constraint| constraint.native_ref.as_deref()),
        )
        .collect::<std::collections::HashSet<_>>();
    let projected_sketch_entity_refs = sketches
        .entities
        .iter()
        .filter_map(|entity| entity.native_ref.as_deref())
        .chain(
            sketches
                .spatial_entities
                .iter()
                .filter_map(|entity| entity.native_ref.as_deref()),
        )
        .collect::<std::collections::HashSet<_>>();
    let projected_dimension_parameters = sketches
        .constraints
        .iter()
        .flat_map(|constraint| {
            crate::design::dimensions::constraint_parameters(&constraint.definition)
        })
        .chain(
            sketches
                .spatial_constraints
                .iter()
                .filter_map(|constraint| constraint.definition.parameter()),
        )
        .collect::<std::collections::HashSet<_>>();

    let native_sketch_relation_ids = native
        .sketch_relations
        .iter()
        .map(|relation| relation.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let ellipses = sketches
        .entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry,
                crate::design::sketches::SketchGeometry::Curve(
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse { .. }
                )
            )
        })
        .filter_map(|entity| entity.native_ref.as_deref())
        .collect::<std::collections::HashSet<_>>();
    let mut native_sketch_relations = NamedRecords::default();
    let mut native_equal_ellipses = NamedRecords::default();
    let mut native_dimensions = NamedRecords::default();
    for constraint in &sketches.constraints {
        let crate::design::sketches::SketchConstraintDefinition::Native {
            native_kind,
            operands,
            ..
        } = &constraint.definition
        else {
            continue;
        };
        let name = constraint_name(constraint.native_ref.as_deref(), &constraint.id);
        if constraint
            .native_ref
            .as_deref()
            .is_some_and(|native_ref| native_sketch_relation_ids.contains(native_ref))
        {
            let returned = operands
                .iter()
                .filter(|operand| {
                    operand
                        .field
                        .as_ref()
                        .is_some_and(|field| field.name.as_str() == "return")
                })
                .map(|operand| operand.native_ref.as_deref())
                .collect::<Vec<_>>();
            if native_kind.as_str() == "equal"
                && matches!(returned.as_slice(), [Some(first), Some(second)]
                    if first != second && ellipses.contains(first) && ellipses.contains(second))
            {
                native_equal_ellipses.push(name);
            } else {
                native_sketch_relations.push(name);
            }
        } else {
            native_dimensions.push(name);
        }
    }
    let elliptical_records = native
        .sketch_curve_identities
        .iter()
        .filter(|curve| ellipses.contains(curve.id.as_str()))
        .filter_map(|curve| {
            Some((
                cadmpeg_f3d_native::ids::native_stream(&curve.id)?,
                curve.record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let typed_constraint_refs = sketches
        .constraints
        .iter()
        .filter(|constraint| {
            !matches!(
                constraint.definition,
                crate::design::sketches::SketchConstraintDefinition::Native { .. }
            )
        })
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .collect::<std::collections::HashSet<_>>();
    let withheld_equal_ellipse_groups = native
        .design_dimension_locus_groups
        .iter()
        .filter(|group| {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&group.id) else {
                return false;
            };
            group.state == 0
                && cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_from_state(
                    u64::from(group.owner_role),
                )
                .0 == [
                    cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind::Equal,
                ]
                && typed_constraint_refs.contains(group.id.as_str())
                && group.loci.iter().any(|locus| {
                    elliptical_records.contains(&(stream, locus.geometry_record_index))
                })
        })
        .map(|group| group.id.as_str())
        .collect();
    let one_operand_frames = native
        .design_dimension_annotation_frames
        .iter()
        .filter(|frame| {
            matches!(frame.operands(), [operand] if operand.geometry_record_index.is_some())
        })
        .map(|frame| frame.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let one_operand_offset_frames = sketches
        .constraints
        .iter()
        .filter(|constraint| {
            matches!(
                constraint.definition,
                crate::design::sketches::SketchConstraintDefinition::Offset { .. }
            ) && constraint
                .native_ref
                .as_deref()
                .is_some_and(|native_ref| one_operand_frames.contains(native_ref))
        })
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .collect();
    for constraint in &sketches.spatial_constraints {
        if !matches!(
            constraint.definition,
            crate::design::sketches::SpatialSketchConstraintDefinition::Native { .. }
        ) {
            continue;
        }
        let name = constraint_name(constraint.native_ref.as_deref(), &constraint.id);
        if constraint
            .native_ref
            .as_deref()
            .is_some_and(|native_ref| native_sketch_relation_ids.contains(native_ref))
        {
            native_sketch_relations.push(name);
        } else {
            native_dimensions.push(name);
        }
    }

    let mut unprojected_sketch_relations = NamedRecords::default();
    let mut unprojected_sketch_pattern_states = NamedRecords::default();
    for relation in &native.sketch_relations {
        if projected_constraint_refs.contains(relation.id.as_str()) {
            continue;
        }
        if crate::design::decode::sketch::sketch_pattern_state(relation)
            .is_some_and(|state| state.stays_native())
        {
            unprojected_sketch_pattern_states.push(relation.id.as_str());
        } else {
            unprojected_sketch_relations.push(relation.id.as_str());
        }
    }

    let unplaced_linked_scopes =
        crate::design::feature_project::reverse_normal::unplaced_linked_scopes(
            &native.design_parameter_scopes,
            native.order_records(),
        );
    let mut gaps = DesignProjectionGaps {
        unplaced_linked_scopes,
        assumed_reference_image_flags: native
            .design_canvas_images
            .iter()
            .filter(|image| image.geometry().flag_assumed())
            .map(|image| image.id.as_str())
            .collect(),
        unresolved_body_bindings: native
            .design_body_bindings
            .iter()
            .filter(|binding| binding.body.is_none() && !binding.history_only)
            .map(|binding| binding.id().as_str())
            .collect(),
        history_only_body_bindings: native
            .design_body_bindings
            .iter()
            .filter(|binding| binding.history_only)
            .map(|binding| binding.id().as_str())
            .collect(),
        unresolved_parameter_owners: native
            .design_parameters
            .iter()
            .filter(|parameter| {
                let Some(owner_record_index) = parameter.owner_record_index() else {
                    return false;
                };
                let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&parameter.id) else {
                    return true;
                };
                !parameter.flags().detached
                    && !resolved_owners.contains(&(stream, owner_record_index))
            })
            .map(|parameter| parameter.id.as_str())
            .collect(),
        untyped_parameter_units: native
            .design_parameters
            .iter()
            .filter(|parameter| crate::design::parameters::has_untyped_unit(parameter))
            .map(|parameter| parameter.id.as_str())
            .collect(),
        native_sketch_relations,
        native_equal_ellipses,
        withheld_equal_ellipse_groups,
        one_operand_offset_frames,
        native_dimensions,
        assumed_unit_sketch_placements: native
            .design_sketch_placements
            .iter()
            .filter(|placement| projected_sketch_refs.contains(placement.id.as_str()))
            .filter(|placement| {
                matches!(
                    placement.frame.form(),
                    cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeLegacy325(_)
                ) && placement.transform()[..3].iter().any(|row| row[3] != 0.0)
            })
            .map(|placement| placement.id.as_str())
            .collect(),
        unprojected_sketch_placements: native
            .design_sketch_placements
            .iter()
            .filter(|placement| !projected_sketch_refs.contains(placement.id.as_str()))
            .map(|placement| placement.id.as_str())
            .collect(),
        unprojected_sketch_points: native
            .sketch_points
            .iter()
            .filter(|point| !projected_sketch_entity_refs.contains(point.id.as_str()))
            .map(|point| point.id.as_str())
            .collect(),
        unprojected_sketch_curves: native
            .sketch_curve_identities
            .iter()
            .filter(|curve| !projected_sketch_entity_refs.contains(curve.id.as_str()))
            .map(|curve| curve.id.as_str())
            .collect(),
        unprojected_sketch_surfaces: native
            .sketch_surfaces
            .iter()
            .filter(|surface| !projected_sketch_entity_refs.contains(surface.id.as_str()))
            .map(|surface| surface.id.as_str())
            .collect(),
        ownerless_sketch_geometry: [
            native
                .sketch_points
                .iter()
                .filter(|point| point.owner_reference.is_none())
                .filter(|point| !projected_sketch_entity_refs.contains(point.id.as_str()))
                .count(),
            native
                .sketch_curve_identities
                .iter()
                .filter(|curve| curve.owner_reference.is_none())
                .filter(|curve| !projected_sketch_entity_refs.contains(curve.id.as_str()))
                .count(),
            native
                .sketch_surfaces
                .iter()
                .filter(|surface| surface.owner_reference.is_none())
                .filter(|surface| !projected_sketch_entity_refs.contains(surface.id.as_str()))
                .count(),
        ],
        unprojected_sketch_texts: native
            .sketch_texts
            .iter()
            .filter(|text| {
                !projected_sketch_entity_refs.contains(text.id.as_str())
                    && crate::design::decode::sketch::sketch_text_neutral_state(text) != Some(false)
            })
            .map(|text| text.id.as_str())
            .collect(),
        unprojected_sketch_text_styles: native
            .sketch_texts
            .iter()
            .filter(|text| {
                !projected_sketch_entity_refs.contains(text.id.as_str())
                    && crate::design::decode::sketch::sketch_text_neutral_state(text) == Some(false)
            })
            .map(|text| text.id.as_str())
            .collect(),
        unprojected_sketch_relations,
        unprojected_sketch_pattern_states,
        unprojected_sketch_flags: native
            .design_sketch_placements
            .iter()
            .filter(|placement| {
                placement
                    .visibility
                    .is_some_and(|visibility| visibility.sketch_flag)
            })
            .map(|placement| placement.id.as_str())
            .collect(),
        unprojected_dimensions: {
            let container_only = container_only_dimension_parameters(native);
            let mut relation_bearing_companions = dimension_typed_companions(
                [
                    &native.design_dimension_locus_pairs,
                    &native.design_dimension_null_locus_pairs,
                ],
                &native.design_dimension_annotation_frames,
                &native.design_dimension_locus_groups,
                &native.design_dimension_recipe_records,
                false,
                cadmpeg_f3d_native::ids::native_stream,
                |_| true,
            );
            for companion in native.design_parameter_companions.iter().filter(|c| {
                c.payload()
                    .is_some_and(|payload| payload.byte_length() > 0)
            }) {
                if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(companion.id()) {
                    relation_bearing_companions.insert((stream, companion.record_index()));
                }
            }
            let relation_bearing_parameters = native
                .design_parameter_owners
                .iter()
                .filter_map(|owner| {
                    let stream = cadmpeg_f3d_native::ids::native_stream(owner.id())?;
                    relation_bearing_companions
                        .contains(&(stream, owner.companion_record_index()))
                        .then_some((stream, owner.parameter_record_index()))
                })
                .collect::<std::collections::HashSet<_>>();
            native.design_parameters.iter().fold(
                NamedRecords::default(),
                |mut unprojected, parameter| {
                    let stream = cadmpeg_f3d_native::ids::native_stream(&parameter.id)
                        .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM);
                    if parameter.kind()
                        != cadmpeg_f3d_native::records::parameters::DesignParameterKind::Dimension
                        || !relation_bearing_parameters.contains(&(stream, parameter.record_index))
                    {
                        return unprojected;
                    }
                    let id = crate::record_ids::neutral_parameter_id(parameter);
                    if !projected_dimension_parameters.contains(&id)
                        && !container_only.contains(&id)
                    {
                        unprojected.push(&parameter.id);
                    }
                    unprojected
                },
            )
        },
        ..DesignProjectionGaps::default()
    };
    let repaired_lost_edge_reference_ids = native
        .design_construction_operand_groups
        .iter()
        .filter(|group| {
            group.selected.as_ref().is_some_and(|selected| {
                selected.entity
                    == cadmpeg_f3d_native::records::topology::construction::DesignGroupEntity::Edge
                    && !selected.slots.is_empty()
            })
        })
        .flat_map(|group| group.lost_edge_references.iter().map(String::as_str))
        .collect::<std::collections::HashSet<_>>();
    gaps.unrepaired_lost_edge_references = native
        .lost_edge_references
        .iter()
        .filter(|reference| !repaired_lost_edge_reference_ids.contains(reference.id.as_str()))
        .map(|reference| reference.id.as_str())
        .collect();
    gaps
}

const UNTYPED_UNITS: &str =
    "decoded Design parameter(s) retain unit tokens without a settled neutral quantity kind.";

/// Charge `code` once for `records`, where there are any. `finding` is what the
/// note says of them, after their count.
fn push_named(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    code: F3dLossCode,
    records: &NamedRecords,
    finding: &str,
) {
    losses.extend(code.note_records_if_any(records, finding));
}

/// Name in one note the parameters that the design layer leaves without a unit.
/// The members of an archive charge one note each before that layer exists.
pub(crate) fn refresh_parameter_unit_loss(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Some(at) = losses
        .iter()
        .position(|loss| loss.code == F3dLossCode::ParameterUnitUntyped.kind())
    else {
        return Ok(());
    };
    let Some(namespace) = ir.native.own(token) else {
        return Ok(());
    };
    let typed = ir
        .design
        .parameters
        .iter()
        .filter(|parameter| {
            matches!(
                parameter.kind,
                Some(cadmpeg_ir::design::units::ValueKind::Integer)
            ) || (parameter.unit.is_some()
                && matches!(
                    parameter.kind,
                    Some(cadmpeg_ir::design::units::ValueKind::Quantity(_))
                ))
        })
        .filter_map(|parameter| {
            parameter
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .collect::<std::collections::HashSet<_>>();
    let mut untyped = NamedRecords::default();
    for parameter in cadmpeg_f3d_native::native::iter_parameters(ctx, namespace) {
        let parameter = parameter?;
        if !typed.contains(parameter.id.as_str())
            && crate::design::parameters::has_untyped_unit(&parameter)
        {
            untyped.push(&parameter.id);
        }
    }
    losses.retain(|loss| loss.code != F3dLossCode::ParameterUnitUntyped.kind());
    if let Some(loss) =
        F3dLossCode::ParameterUnitUntyped.note_records_if_any(&untyped, UNTYPED_UNITS)
    {
        losses.insert(at, loss);
    }
    Ok(())
}

fn push_loss_vec(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    code: F3dLossCode,
    args: std::fmt::Arguments<'_>,
) {
    losses.push(code.note(args.to_string()));
}

const PARAMETER_FRAME_PART: &str = "parameter-frame";

fn give_up_unparsed_parameter_records(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    given_up: &mut Vec<GivenUpPart>,
    unparsed: &[crate::design::decode::parameters::UnparsedParameterRecords],
) -> Result<(), CodecError> {
    for records in unparsed {
        let bytes = scan.entry_bytes(&records.stream)?;
        let stream = cadmpeg_ir::StreamName::try_from(records.stream.clone())
            .map_err(CodecError::malformed)?;
        for frame in &records.frames {
            let window = bytes
                .get(frame.clone())
                .ok_or_else(|| CodecError::malformed("F3D parameter frame escapes its stream"))?;
            let part = Part::at(
                "f3d",
                PARAMETER_FRAME_PART,
                u64_from_index(frame.start),
                window,
                [ArenaClass::Design],
            )
            .in_stream(stream.clone());
            given_up.push(ctx.give_up_part(
                part,
                Cause::Undecoded,
                Cause::Undecoded.error("F3D parameter frame matches no parameter grammar"),
            )?);
        }
    }
    Ok(())
}

fn report_parameter_findings(report: &mut DecodeBody, prereqs: &prereqs::ProductPrereqs) {
    for (counts, code, subject, finding) in [
        (
            &prereqs.design_parameter_trailer_flags,
            F3dLossCode::ParameterTrailerFlagUninterpreted,
            "parameter(s)",
            "set an uninterpreted flag in the expression trailer.",
        ),
        (
            &prereqs.design_parameter_driven_flags,
            F3dLossCode::ParameterDrivenFlagAssumed,
            "parameter(s)",
            "set the second flag byte of the expression trailer, read as the driven flag (f3d-open-items.md DR-144).",
        ),
        (
            &prereqs.design_parameter_null_owners,
            F3dLossCode::ParameterOwnerUnstored,
            "parameter(s)",
            "store the null owner in the compact null-owner form; they are read without an owner binding.",
        ),
        (
            &prereqs.design_parameter_header_flags,
            F3dLossCode::ParameterHeaderFlagUninterpreted,
            "parameter(s)",
            "set the header flag at offset 21, and no sheet-metal rule record names them; the flag is not interpreted (f3d-open-items.md DR-1007).",
        ),
        (
            &prereqs.design_parameter_owner_trailer_flags,
            F3dLossCode::ParameterOwnerTrailerFlagUninterpreted,
            "parameter owner(s)",
            "set the final byte of the compact trailer before the companion reference; the flag is not interpreted.",
        ),
    ] {
        for held in counts {
            push_loss_vec(
                &mut report.losses,
                code,
                format_args!(
                    "{} decoded {subject} in {} {finding}",
                    held.count, held.stream
                ),
            );
        }
    }
}

/// A user parameter in a language whose name for it the decoder does not know
/// reads as a feature parameter when nothing but that name states which it is.
fn report_assumed_source_kinds(report: &mut DecodeBody, parameters: &[DesignParameter]) {
    let assumed = parameters
        .iter()
        .filter(|parameter| {
            parameter.kind() == DesignParameterKind::Feature
                && parameter.owner_record_index().is_none()
                && !parameter.flags().detached
                && !is_feature_input_source_kind(parameter.source_kind().as_str())
        })
        .map(|parameter| parameter.id.as_str())
        .collect();
    push_named(
        &mut report.losses,
        F3dLossCode::ParameterSourceKindAssumed,
        &assumed,
        "parameter(s) without an owner state a source kind that is neither a known feature input nor a known user parameter name; they are read as feature parameters.",
    );
}

fn report_unparsed_parameter_owners(report: &mut DecodeBody, parameters: &[String]) {
    push_named(
        &mut report.losses,
        F3dLossCode::ParameterOwnerUnparsed,
        &parameters.iter().map(String::as_str).collect(),
        "Design parameter owner binding(s) match no owner grammar; their parameters state an unresolved owner.",
    );
}

fn states_operands(emboss: &cadmpeg_ir::design::ops::dressup::Emboss) -> bool {
    use cadmpeg_ir::design::ops::dressup::EmbossEffect;
    use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks};

    fn named<O: MemberOrder>(picks: &Picks<O>) -> bool {
        let Picks::Named(members) = picks else {
            return false;
        };
        let members = members.as_slice();
        !members.is_empty()
            && members.iter().all(|pick| {
                pick.resolved.is_some() || !matches!(pick.target, PickTarget::Native { .. })
            })
    }
    named(&emboss.profile.picks)
        && emboss.face.as_ref().is_some_and(|face| named(&face.picks))
        && matches!(
            emboss.effect,
            EmbossEffect::Emboss { depth: Some(_) } | EmbossEffect::Engrave { depth: Some(_) }
        )
}

pub(crate) fn report_unstated_embosses(
    ir: &CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let unstated = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Emboss(emboss)
                    if !states_operands(emboss)
            )
        })
        .map(|feature| feature.id.as_str())
        .collect::<NamedRecords>();
    push_named(
        losses,
        F3dLossCode::FeatureScopePayloadUninterpreted,
        &unstated,
        "Emboss feature(s) do not state their profile, their face, or their depth.",
    );
}

fn stated_paste_objects(
    scopes: &[cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
) -> std::collections::HashSet<(Option<&str>, u32)> {
    scopes
        .iter()
        .filter_map(|scope| {
            let construction = scope.base_feature_construction()?;
            let object = construction.timeline_owner()?;
            (construction.copy_source_suffixes().len() != 0)
                .then(|| (cadmpeg_f3d_native::ids::native_stream(&scope.id), object))
        })
        .collect()
}

fn is_stated_paste(
    stated: &std::collections::HashSet<(Option<&str>, u32)>,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
) -> bool {
    stated.contains(&(
        cadmpeg_f3d_native::ids::native_stream(&scope.id),
        scope.record_index,
    ))
}

fn report_design_projection_gaps(
    report: &mut DecodeBody,
    native: &F3dNative,
    sketches: &crate::design::sketches::Sketches,
) {
    let gaps = design_projection_gaps(native, sketches);
    let history_budget_skips = native
        .asm_histories
        .iter()
        .filter(|history| history.binding_budget_exceeded)
        .map(|history| history.id.as_str())
        .collect::<NamedRecords>();
    push_named(
        &mut report.losses,
        F3dLossCode::HistoryBindingBudgetExceeded,
        &history_budget_skips,
        "ASM history stream(s) retain only their state headers, with no bulletin boards, history records or historical topology, because their estimated retained size exceeded the decode session's remaining retained-byte allowance.",
    );
    let stopped_derivations = native
        .sketch_derivations
        .iter()
        .filter(|derivation| derivation.recipe_search_exhausted)
        .map(|derivation| derivation.id.as_str())
        .collect::<NamedRecords>();
    push_named(
        &mut report.losses,
        F3dLossCode::FaceRecipeMatchWorkExceeded,
        &stopped_derivations,
        "sketch derivation source(s) stay unresolved because their recipe search reached its work limit.",
    );
    let recipe_search_skips = native
        .design_edge_operands
        .iter()
        .filter(|operand| operand.recipe_search_exhausted)
        .map(|operand| (operand.id.as_str(), 1))
        .chain(
            native
                .design_face_operands
                .iter()
                .map(|operand| {
                    (
                        operand.id.as_str(),
                        u64::from(operand.recipe_search_exhaustions),
                    )
                })
                .filter(|(_, searches)| *searches != 0),
        )
        .collect::<Vec<_>>();
    for cap in cadmpeg_f3d_native::records::feature::patterns::RectangularPatternSearchCap::ALL {
        let capped_pattern_searches = native
            .design_parameter_scopes
            .iter()
            .filter(|scope| {
                scope
                    .rectangular_pattern_construction()
                    .is_some_and(|construction| construction.instance_search_cap() == Some(cap))
            })
            .map(|scope| scope.id.as_str())
            .collect::<NamedRecords>();
        push_named(
            &mut report.losses,
            F3dLossCode::FeaturePatternInstanceSearchCapped,
            &capped_pattern_searches,
            &format!(
                "rectangular pattern(s) have no instance transforms or direction because their instance search exceeded the local cap {} ({}).",
                cap.name(),
                cap.limit(),
            ),
        );
    }
    if !recipe_search_skips.is_empty() {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::RecipeSideSearchBudgetExceeded,
            format_args!(
                "{} Design recipe program(s) retain no recipe structure because their side-sequence search exceeded the local work cap RECIPE_SIDE_SEARCH_WORK ({}). Records: {}.",
                recipe_search_skips
                    .iter()
                    .map(|(_, searches)| searches)
                    .sum::<u64>(),
                crate::design::decode::operands::recipe_structure::RECIPE_SIDE_SEARCH_WORK,
                recipe_search_skips
                    .iter()
                    .map(|(operand, _)| *operand)
                    .collect::<NamedRecords>(),
            ),
        );
    }
    for history in &native.asm_histories {
        for error in history.framing_errors() {
            push_loss_vec(
                &mut report.losses,
                F3dLossCode::HistoryRecordFramingFailed,
                format_args!(
                    "A span of ASM history {} remains opaque because record framing failed: {error}.",
                    history.id
                ),
            );
        }
    }
    push_named(
        &mut report.losses,
        F3dLossCode::DesignBodyBindingUnresolved,
        &gaps.unresolved_body_bindings,
        "Design body-map pair(s) do not resolve to a body in the named BREP blob.",
    );
    push_named(
        &mut report.losses,
        F3dLossCode::HistoryOnlyBodyOmitted,
        &gaps.history_only_body_bindings,
        "Design body-map pair(s) name a body outside the current model: every Body container omits its entity and its browser node is hidden. The body stays in the named BREP blob and in the native body map, and does not reach `geometry.bodies`; the appearance, physical material and display name of its body-presentation record stay native with it.",
    );

    push_named(
        &mut report.losses,
        F3dLossCode::ReferenceImageFlagAssumed,
        &gaps.assumed_reference_image_flags,
        "Canvas image(s) store a zero flag byte before the second boundary segment; the decoder places each image by its boundary segments and payload frame and assumes that the byte leaves the placement unchanged (DR-308).",
    );

    push_named(
        &mut report.losses,
        F3dLossCode::EdgeReferenceLostUnrepaired,
        &gaps.unrepaired_lost_edge_references,
        "source parametric edge reference(s) were marked EDGE_REFERENCE_LOST and have no independent complete selection proof.",
    );
    for scope in &native.design_parameter_scopes {
        if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Emboss {
            continue;
        }
        let (code, reason) = if scope.emboss_construction().is_some() {
            (
                F3dLossCode::EmbossControlsNative,
                "control words, native pairs, selection links, contour membership, and placement retain their native interpretation; scalar-owner links also expose independent Wrap parameters",
            )
        } else {
            (
                F3dLossCode::EmbossPrefixUnparsed,
                "the operation prefix does not match an admitted native Emboss form",
            )
        };
        report
            .losses
            .push(code.note(format!("{}: {reason}.", scope.id)));
    }
    let is_emboss = |scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope| {
        scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Emboss
    };
    let positioned = if native.design_parameter_scopes.iter().any(is_emboss) {
        crate::design::features::scope_ids(&native.design_parameter_scopes, native.order_records())
    } else {
        std::collections::HashSet::new()
    };
    let stated_pastes = stated_paste_objects(&native.design_parameter_scopes);
    let uninterpreted_scopes = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| {
            let counted_as_feature = is_emboss(scope) && positioned.contains(&scope.id);
            !counted_as_feature
                && !is_stated_paste(&stated_pastes, scope)
                && scope.occurrence_transfer.is_none()
                && scope.occurrence_transfer_intent.is_none()
                && scope.captured_positions.is_none()
                && scope.payload().is_uninterpreted()
        })
        .map(|scope| scope.id.as_str())
        .collect::<NamedRecords>();
    push_named(
        &mut report.losses,
        F3dLossCode::FeatureScopePayloadUninterpreted,
        &uninterpreted_scopes,
        "native feature scope(s) retain their source envelope without interpreted specialized operation data.",
    );
    for unplaced in &gaps.unplaced_linked_scopes {
        let (code, reason) = if unplaced.shared {
            (
                F3dLossCode::FeatureReverseNormalLinkShared,
                "several timeline items carry that link",
            )
        } else {
            (
                F3dLossCode::FeatureReverseNormalLinkUnplaced,
                "no timeline item carries that link",
            )
        };
        push_loss_vec(
            &mut report.losses,
            code,
            format_args!(
                "Reverse Normal scope {} with link {} takes no timeline position: {reason}.",
                unplaced.scope_id, unplaced.link
            ),
        );
    }
    let with_ownerless = |finding: &str, count: usize| {
        if count == 0 {
            finding.to_owned()
        } else {
            format!("{finding} {count} of them name(s) no owning sketch.")
        }
    };
    let [ownerless_points, ownerless_curves, ownerless_surfaces] = gaps.ownerless_sketch_geometry;
    let points = with_ownerless(
        "decoded sketch point(s) have no neutral sketch entity.",
        ownerless_points,
    );
    let curves = with_ownerless(
        "decoded sketch curve(s) have no neutral sketch entity.",
        ownerless_curves,
    );
    let surfaces = with_ownerless(
        "decoded sketch surface(s) have no neutral spatial sketch entity.",
        ownerless_surfaces,
    );
    for (code, records, finding) in [
        (
            F3dLossCode::ParameterOwnerUnrecognized,
            &gaps.unresolved_parameter_owners,
            "decoded Design parameter owner binding(s) have no recognized feature scope.",
        ),
        (
            F3dLossCode::ParameterUnitUntyped,
            &gaps.untyped_parameter_units,
            UNTYPED_UNITS,
        ),
        (
            F3dLossCode::SketchRelationNativeRetained,
            &gaps.native_sketch_relations,
            "sketch relation(s) retain native operands because no unique neutral relation was resolved.",
        ),
        (
            F3dLossCode::SketchEqualEllipsesNative,
            &gaps.native_equal_ellipses,
            "sketch relation(s) with only the equal bit on two elliptical entities retain native operands because the neutral equal relation takes only lines and circular entities.",
        ),
        (
            F3dLossCode::SketchEqualEllipsesNative,
            &gaps.withheld_equal_ellipse_groups,
            "dimension locus group(s) whose owner role names the equal constraint and no other constraint, and that hold an elliptical entity, take the relation of their loci and withhold the equal relation, because the neutral equal relation takes only lines and circular entities.",
        ),
        (
            F3dLossCode::SketchOffsetOneOperandAssumed,
            &gaps.one_operand_offset_frames,
            "offset dimension(s) come from a `Linear Dimension*` annotation frame with one curve operand and no null locus, read as the single-source offset form.",
        ),
        (
            F3dLossCode::SketchDimensionNativeRetained,
            &gaps.native_dimensions,
            "sketch dimension(s) retain native operands because no unique neutral dimension was resolved.",
        ),
        (
            F3dLossCode::SketchPlacementUnitAssumed,
            &gaps.assumed_unit_sketch_placements,
            "Sketch placement frame(s) of 325 bytes have a translation that is read in centimetres.",
        ),
        (
            F3dLossCode::SketchPlacementUnprojected,
            &gaps.unprojected_sketch_placements,
            "decoded Sketch placement(s) have no neutral sketch.",
        ),
        (
            F3dLossCode::SketchPointUnprojected,
            &gaps.unprojected_sketch_points,
            points.as_str(),
        ),
        (
            F3dLossCode::SketchCurveUnprojected,
            &gaps.unprojected_sketch_curves,
            curves.as_str(),
        ),
        (
            F3dLossCode::SketchSurfaceUnprojected,
            &gaps.unprojected_sketch_surfaces,
            surfaces.as_str(),
        ),
        (
            F3dLossCode::SketchTextUnprojected,
            &gaps.unprojected_sketch_texts,
            "decoded sketch text record(s) have no neutral sketch entity.",
        ),
        (
            F3dLossCode::SketchTextStyleUnprojected,
            &gaps.unprojected_sketch_text_styles,
            "decoded sketch text record(s) retain unsupported style or orientation state.",
        ),
        (
            F3dLossCode::SketchPatternStateUnprojected,
            &gaps.unprojected_sketch_pattern_states,
            "sketch pattern(s) retain unsupported symmetry, suppression or flag state.",
        ),
        (
            F3dLossCode::SketchGeometryFlagUnprojected,
            &gaps.unprojected_sketch_flags,
            "sketch Geometry member(s) set the byte-34 flag; the native sketch visibility keeps it as sketch_flag.",
        ),
        (
            F3dLossCode::SketchRelationUnprojected,
            &gaps.unprojected_sketch_relations,
            "decoded sketch relation(s) have no neutral constraint.",
        ),
        (
            F3dLossCode::DimensionUnprojected,
            &gaps.unprojected_dimensions,
            "Design dimension parameter(s) have no parameter-backed neutral or native sketch constraint.",
        ),
    ] {
        push_named(&mut report.losses, code, records, finding);
    }
}

/// The first BREP entry of each selected basename. An entry whose payload does
/// not read has no facts.
fn model_brep_candidates<'s>(
    scan: &'s ContainerScan<'_>,
    blob_names: &[String],
) -> Vec<&'s BrepFacts> {
    blob_names
        .iter()
        .filter_map(|name| {
            container::design_breps(scan)
                .find(|brep| brep.name.rsplit('/').next() == Some(name.as_str()))
        })
        .collect()
}

/// result names them.
fn try_decode_text_model(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<(BrepFacts, Brep, NamedRecords)>, CodecError> {
    let mut parts: Vec<(BrepFacts, Brep)> = Vec::new();
    let mut undecoded = NamedRecords::default();
    for name in container::text_brep_names(scan) {
        let bytes = scan.entry_bytes(name)?;
        let framed = match scan.text_breps.get(name) {
            Some(crate::container::TextBrepFraming::Parsed(stream)) => Ok(stream),
            Some(
                crate::container::TextBrepFraming::Unframed(error)
                | crate::container::TextBrepFraming::Malformed(error),
            ) => Err(CodecError::malformed(error)),
            Some(crate::container::TextBrepFraming::UnsupportedLength(error)) => {
                Err(CodecError::NotImplemented(error.to_string()))
            }
            None => Err(CodecError::malformed("the text stream was not framed")),
        };
        let read = framed.and_then(|stream| {
            brep::decode_text(ctx, stream, bytes, name, cadmpeg_f3d_native::ids::ID_FORMAT).map(
                |mut decoded| {
                    for diagnostic in &stream.framing {
                        use cadmpeg_asm::sat::StreamDiagnosticKind;
                        let code = match diagnostic.kind {
                            StreamDiagnosticKind::SharedPcurveUnit => {
                                F3dLossCode::GeometrySharedPcurveUnitConflict
                            }
                            StreamDiagnosticKind::Unread => F3dLossCode::KernelRecordsUnread,
                            StreamDiagnosticKind::Metadata | StreamDiagnosticKind::Terminator => {
                                F3dLossCode::TextHeaderNoncanonical
                            }
                            StreamDiagnosticKind::Tolerance => {
                                F3dLossCode::KernelHeaderToleranceUnresolved
                            }
                            StreamDiagnosticKind::Units => {
                                F3dLossCode::KernelHeaderMetadataUnresolved
                            }
                        };
                        decoded.framing_losses.push(code.note(format!(
                            "{name}: byte {}: {}",
                            diagnostic.error.offset, diagnostic.error.reason
                        )));
                    }
                    (stream, decoded)
                },
            )
        });
        let (stream, mut decoded) = match read {
            Ok(read) => read,
            Err(error) => {
                let cause = Cause::Unreadable.of(&error);
                given_up.extend(scan.give_up_entry(ctx, name, cause, error)?);
                undecoded.push(name);
                continue;
            }
        };
        if decoded.asm.surfaces.is_empty()
            && decoded.asm.points.is_empty()
            && decoded.asm.faces.is_empty()
        {
            given_up.extend(decoded.give_up_withheld(ctx, scan, name, None)?);
            continue;
        }
        let mut header = stream.header.as_kernel_header();
        header.scale = match stream.header.units() {
            cadmpeg_asm::sat::TextUnits::Declared(scale) => Some(scale.get()),
            cadmpeg_asm::sat::TextUnits::Unspecified => None,
        };

        parts.push((
            BrepFacts {
                name: name.to_owned(),
                uncompressed_len: u64_from_index(bytes.len()),
                empty_history: true,
                kernel: Some(KernelFraming::Text {
                    header,
                    terminator: stream.terminator,
                }),
                sha256: Some(cadmpeg_ir::hash::digest::Sha256Digest::digest(bytes)),
                history_boundary: None,
                cached_history_header: None,
                lazy: false,
            },
            decoded,
        ));
    }
    let qualify = parts.len() > 1;
    let mut merged: Option<(BrepFacts, Brep)> = None;
    for (facts, mut part) in parts {
        let namespace = qualify.then(|| facts.name.rsplit('/').next().unwrap_or(&facts.name));
        given_up.extend(part.give_up_withheld(ctx, scan, &facts.name, namespace)?);
        if let Some(namespace) = namespace {
            part.qualify_ids(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, namespace)?;
        }
        match &mut merged {
            None => merged = Some((facts, part)),
            Some((_, whole)) => whole.append(part),
        }
    }
    Ok(merged.map(|(facts, whole)| (facts, whole, undecoded)))
}

struct GeometryIndex {
    primary_model_brep_name: String,
    annotation_records: Vec<cadmpeg_asm::brep::annotations::AnnotationRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeCompact {
    Off,
    Standalone,
    ArchiveMember,
}

impl NativeCompact {
    fn keep_arena(self, arena: &str) -> bool {
        match self {
            Self::Off => true,
            Self::Standalone => {
                !F3dNative::is_never_linked_source_backed(arena)
                    || F3dNative::kept_until_standalone_compact(arena)
            }
            Self::ArchiveMember => {
                !F3dNative::is_never_linked_source_backed(arena)
                    || F3dNative::kept_until_f3z_compact(arena)
            }
        }
    }
}

#[derive(Debug)]
struct DecodeSessionState {
    token: NativeToken,
    admitted_entities: u64,
    report_scope: crate::report::ReportScope,
    model_body_count: Option<usize>,
    model_selection_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: Vec<GivenUpPart>,
    native_compact: NativeCompact,
}

struct DeferredBodylessInputs {
    /// The losses of a document whose geometry a B-rep stream had to give.
    untransferred_brep: Vec<cadmpeg_ir::report::loss::LossNote>,
    model_body_maps_empty: bool,
    model_body_maps_explicitly_empty: bool,
    has_appearance: bool,
    decoded_appearances: usize,
    material_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    mesh_projection: MeshProjection,
}

struct GeometrySessionPath {
    index: GeometryIndex,
}

enum SessionPath {
    Geometry(Box<GeometrySessionPath>),
    Bodyless {
        untransferred_brep: Vec<cadmpeg_ir::report::loss::LossNote>,
        mesh_projection: MeshProjection,
        model_body_maps_empty: bool,
        model_body_maps_explicitly_empty: bool,
    },
}

fn store_bodyless_design(
    scan: &ContainerScan<'_>,
    mut design: design_intent::DesignNative,
    native: &mut F3dNative,
    sketches: &crate::design::sketches::Sketches,
    ir: &CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(ScopeHistories, Vec<crate::design::parameters::Parameter>), CodecError> {
    let tails = std::mem::take(&mut design.body_history_tails);
    let parameters = std::mem::take(&mut design.parameters);
    let scope_histories = std::mem::take(&mut design.scope_histories);
    let outputs = std::mem::take(&mut design.outputs);
    design.store(native);
    attach_design(
        scan,
        native,
        &crate::history::owners::AttachInputs {
            sketches,
            parameters: &parameters,
            scope_histories: &scope_histories,
            outputs: &outputs,
            history_owners: &std::collections::HashMap::new(),
        },
        ir,
        losses,
    )?;
    losses.extend(crate::history::body_history_tail::losses(
        &tails,
        &ir.model.product_definitions,
    ));
    Ok((scope_histories, parameters))
}

pub(crate) fn attach_design(
    scan: &ContainerScan<'_>,
    native: &mut F3dNative,
    inputs: &crate::history::owners::AttachInputs<'_>,
    ir: &CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let owners = crate::history::owners::decide(scan, native, inputs, ir, losses)?;
    publish(native, inputs.outputs, owners);
    crate::design::configurations::configure(native, &inputs.outputs.made);
    Ok(())
}

/// States on each scope the bodies that it makes and the component that owns
/// it.
fn publish(
    native: &mut F3dNative,
    outputs: &crate::design::made::ScopeOutputs,
    mut owners: std::collections::HashMap<String, crate::history::owners::ScopeOwner>,
) {
    for scope in &mut native.design_parameter_scopes {
        let crate::history::owners::ScopeOwner { owner, kept } =
            owners.remove(&scope.id).unwrap_or_default();
        let (mut bodies, unbound) = outputs.made.of(&scope.id).published();
        if let Some(kept) = kept {
            bodies.retain(|body| kept.contains(body));
        }
        scope.output_bodies = bodies;
        scope.unbound_outputs = unbound;
        scope.history_inferred = outputs.inferred.contains(&scope.id);
        scope.inserted_body_kind = outputs.inserted_kinds.get(&scope.id).copied();
        scope.product_owner = owner;
    }
}

enum DesignState {
    Projected(Box<design_intent::DesignNative>),
    Absent,
}

enum FinalizePath {
    Geometry(GeometryIndex),
    Bodyless(DeferredBodylessInputs),
}

pub(crate) fn saved_free_edge_bodies_loss(
    ir: &cadmpeg_ir::CadIr,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let owned = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .collect::<std::collections::BTreeSet<_>>();
    let unowned = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| {
            cadmpeg_asm::brep::emit::is_saved_free_edge_body(&body.id) && !owned.contains(&body.id)
        })
        .map(|body| body.id.as_str())
        .collect::<NamedRecords>();
    F3dLossCode::SavedFreeEdgeBodyUnowned.note_records_if_any(
            &unowned,
            "saved free-edge bodies have no product-definition owner; their component placement is not assigned.",
        )
}

fn declares_current_body(
    bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
    members: &[cadmpeg_f3d_native::records::bodies::DesignBodyMember],
) -> bool {
    let past = bindings
        .iter()
        .filter(|binding| binding.history_only)
        .map(|binding| {
            (
                cadmpeg_f3d_native::ids::native_stream(binding.id()),
                binding.entity_suffix,
            )
        })
        .collect::<std::collections::BTreeSet<_>>();
    bindings.iter().any(|binding| !binding.history_only)
        || members.iter().any(|member| {
            !past.contains(&(
                cadmpeg_f3d_native::ids::native_stream(member.id()),
                member.entity_suffix,
            ))
        })
}

impl FinalizePath {
    fn component_bodies(
        &self,
        bodies: &[cadmpeg_ir::topology::Body],
        has_pending_body_source: bool,
        scan: &ContainerScan<'_>,
    ) -> Option<std::collections::BTreeSet<cadmpeg_ir::ids::BodyId>> {
        match self {
            Self::Geometry(_) => Some(
                bodies
                    .iter()
                    .filter(|body| !cadmpeg_asm::brep::emit::is_saved_free_edge_body(&body.id))
                    .map(|body| body.id.clone())
                    .collect(),
            ),
            Self::Bodyless(inputs)
                if !has_pending_body_source
                    && (inputs.model_body_maps_empty
                        || bodies.is_empty() && container::brep_entries(scan).next().is_none()) =>
            {
                Some(std::collections::BTreeSet::new())
            }
            Self::Bodyless(_) => None,
        }
    }
}

struct F3dDecodeSession<'a> {
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
    scan: &'a ContainerScan<'a>,
    native: F3dNative,
    replaced_subentity_tags: Vec<cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag>,
    ir: CadIr,
    source_attributes: std::collections::BTreeMap<String, String>,
    report: DecodeBody,
    report_scope: crate::report::ReportScope,
    unknowns: Vec<UnknownRecord>,
    untyped: std::collections::BTreeSet<cadmpeg_core::decode::ArenaClass>,
    admitted_entities: u64,
    scope_histories: ScopeHistories,
    parameters: Vec<crate::design::parameters::Parameter>,
    history_owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    superseded_poses: std::collections::BTreeSet<String>,
    insertion_frames: InsertionFrames,
    removed_occurrences: crate::design::decode::removed_occurrences::RemovalTargets,
    sketches: crate::design::sketches::Sketches,
    tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    joints: Vec<ScopeJoint>,
    prefetched_act: Option<crate::act::DecodedAct>,
    decode_digest: Option<cadmpeg_ir::hash::digest::Sha256Digest>,
    native_compact: NativeCompact,
}

impl<'a> F3dDecodeSession<'a> {
    fn from_geometry(
        ctx: &'a DecodeContext<'a>,
        scan: &'a ContainerScan<'a>,
        primary_model_brep: &BrepFacts,
        mut brep: Brep,
        body_visibilities: Vec<cadmpeg_f3d_native::records::bodies::BodyVisibility>,
        undecoded_candidates: &NamedRecords,
        session_state: DecodeSessionState,
    ) -> Result<(Self, SessionPath), CodecError> {
        let DecodeSessionState {
            token,
            admitted_entities: _,
            report_scope,
            model_body_count,
            model_selection_losses,
            mut given_up,
            native_compact,
        } = session_state;
        let replaced_subentity_tags = std::mem::take(&mut brep.replaced_subentity_tags);
        let mut untyped = std::collections::BTreeSet::new();
        let stats = &brep.asm.stats;
        if !undecoded_candidates.is_empty()
            || stats.missing_face_surfaces() != 0
            || stats.unknown_surface_faces() != 0
            || stats.procedural_curve_edges() != 0
            || stats.undecoded_pcurve_refs() != 0
            || stats.partial_procedural_supports != 0
            || stats.other_records() != 0
        {
            untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
        }
        let mut report = crate::report::build_decode_report(
            scan,
            cadmpeg_ir::report::decode::DecodeTransfer::at(ctx.depth(), true),
            geometry_losses(&brep),
        )?;
        report.losses.extend(model_selection_losses);
        report
            .losses
            .extend(undecoded_blobs_loss(undecoded_candidates));
        let design_body_bindings = crate::design::decode::body::decode_design_body_bindings(
            ctx,
            scan,
            Some(&primary_model_brep.name),
            &brep.asm.body_native_keys,
            &brep.ordinal_blobs,
        )?;
        let (prefetched_act, ir_res) = if cadmpeg_core::parallelism() > 1 {
            cadmpeg_f3d_native::scoped::join(
                true,
                || Some(crate::act::decode(scan)),
                || build_geometry_ir(ctx, scan, primary_model_brep, brep, native_compact),
            )
        } else {
            (
                None,
                build_geometry_ir(ctx, scan, primary_model_brep, brep, native_compact),
            )
        };
        let (mut ir, source_attributes, mut native, asm_remainder) = ir_res?;
        crate::design::decode::up_axis::apply(
            crate::design::decode::up_axis::decode_document_up_axis(scan),
            &mut ir.up_axis,
            &mut report.losses,
        );
        let projected_ends = crate::geometry_admission::admit(ctx, &mut ir, &mut report.losses)?;
        crate::geometry_admission::record_projected(&mut report.coverage, projected_ends);
        let mut admitted_entities = u64_from_index(ir.entity_count());
        let AsmTransferRemainder {
            unknowns,
            stats: _,
            mut annotation_records,
            unbounded_faces: _,
            withheld: _,
            undecoded_procedural_curve_edges: _,
            approximated_procedural_curve_edges: _,
            retained_kinds: _,
        } = asm_remainder;
        let (subds, subd_losses) = crate::tsm::decode(ctx, scan, &mut given_up)?;
        // No v11 form states a `cage` yet (its forms are unresolved), so each
        // cage lies outside every form's `cage` and belongs to a body of its
        // own (§5.6). Interim: the source states no display name, colour, or
        // visibility for that body.
        for surface in subds {
            let key = surface.id.key();
            let body = cadmpeg_ir::ids::BodyId::compose(
                &cadmpeg_ir::identity_namespace!("f3d", "tspline", "body"),
                key.clone(),
            );
            let region = cadmpeg_ir::ids::RegionId::compose(
                &cadmpeg_ir::identity_namespace!("f3d", "tspline", "region"),
                key.clone(),
            );
            let shell = cadmpeg_ir::ids::ShellId::compose(
                &cadmpeg_ir::identity_namespace!("f3d", "tspline", "shell"),
                key,
            );
            annotation_records.extend([
                AnnotationRecord::built(&body),
                AnnotationRecord::built(&region),
                AnnotationRecord::built(&shell),
            ]);
            ir.geometry.push_cage_object(surface, body, region, shell);
        }
        crate::report::record_body_inventory(&mut report, None, model_body_count);
        project_mesh_bodies(ctx, scan, &mut ir, &mut native, &mut report, &mut given_up)?;
        report.losses.extend(subd_losses);
        native.body_visibilities = body_visibilities;
        native.design_body_bindings = design_body_bindings;
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut admitted_entities,
            "admit F3D geometry entities",
        )?;
        Ok((
            Self {
                given_up,
                ctx,
                token,
                scan,
                native,
                replaced_subentity_tags,
                ir,
                source_attributes,
                report,
                report_scope,
                unknowns,
                untyped,
                admitted_entities,
                scope_histories: ScopeHistories::default(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                superseded_poses: std::collections::BTreeSet::new(),
                insertion_frames: InsertionFrames::default(),
                removed_occurrences:
                    crate::design::decode::removed_occurrences::RemovalTargets::default(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                prefetched_act,
                decode_digest: None,
                native_compact,
            },
            SessionPath::Geometry(Box::new(GeometrySessionPath {
                index: GeometryIndex {
                    primary_model_brep_name: primary_model_brep.name.clone(),
                    annotation_records,
                },
            })),
        ))
    }

    fn from_metadata(
        ctx: &'a DecodeContext<'a>,
        scan: &'a ContainerScan<'a>,
        session_state: DecodeSessionState,
        brep_outcome: &ModelBrepOutcome,
    ) -> Result<(Self, SessionPath), CodecError> {
        let DecodeSessionState {
            token,
            admitted_entities,
            report_scope,
            model_body_count,
            model_selection_losses,
            mut given_up,
            native_compact,
        } = session_state;
        let MetadataIr {
            mut ir,
            source_attributes,
            unknowns,
        } = build_metadata_ir(scan)?;
        let mut native = F3dNative::default();
        let mut report = crate::report::build_decode_report(
            scan,
            cadmpeg_ir::report::decode::DecodeTransfer::at(ctx.depth(), false),
            vec![material_untransferred()],
        )?;
        report.losses.extend(model_selection_losses);
        crate::design::decode::up_axis::apply(
            crate::design::decode::up_axis::decode_document_up_axis(scan),
            &mut ir.up_axis,
            &mut report.losses,
        );
        crate::report::record_body_inventory(&mut report, None, model_body_count);
        let mesh_projection =
            project_mesh_bodies(ctx, scan, &mut ir, &mut native, &mut report, &mut given_up)?;
        let mut untyped = std::collections::BTreeSet::new();
        if container::design_breps(scan).next().is_some()
            || container::text_brep_names(scan).next().is_some()
        {
            untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
        }
        Ok((
            Self {
                given_up,
                ctx,
                token,
                scan,
                native,
                replaced_subentity_tags: Vec::new(),
                ir,
                source_attributes,
                report,
                report_scope,
                unknowns,
                untyped,
                admitted_entities,
                scope_histories: ScopeHistories::default(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                superseded_poses: std::collections::BTreeSet::new(),
                insertion_frames: InsertionFrames::default(),
                removed_occurrences:
                    crate::design::decode::removed_occurrences::RemovalTargets::default(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                prefetched_act: None,
                decode_digest: None,
                native_compact,
            },
            SessionPath::Bodyless {
                untransferred_brep: untransferred_brep(scan, brep_outcome),
                mesh_projection,
                model_body_maps_empty: matches!(
                    brep_outcome,
                    ModelBrepOutcome::NoPhysicalModel | ModelBrepOutcome::ExplicitlyEmpty
                ),
                model_body_maps_explicitly_empty: matches!(
                    brep_outcome,
                    ModelBrepOutcome::ExplicitlyEmpty
                ),
            },
        ))
    }

    fn admit_model_entities(&mut self, operation: &'static str) -> Result<(), CodecError> {
        self.ctx.admit_entities(
            u64_from_index(self.ir.entity_count()),
            &mut self.admitted_entities,
            operation,
        )
    }

    fn into_result(
        mut self,
        path: SessionPath,
        pending: Option<PendingBeside>,
    ) -> Result<AuthoredDecoded, CodecError> {
        self.admit_model_entities("admit F3D geometry entities")?;
        let BesidePrereqs {
            mut prereqs,
            material_assets,
            decode_digest: _,
        } = self.decode_product_prereqs(&path, pending)?;
        self.report
            .losses
            .extend(prereqs.design_parameter_scope_losses.iter().cloned());
        self.report
            .losses
            .extend(prereqs.design_record_losses.iter().cloned());
        give_up_unparsed_parameter_records(
            self.ctx,
            self.scan,
            &mut self.given_up,
            &prereqs.design_parameter_unparsed,
        )?;
        report_parameter_findings(&mut self.report, &prereqs);
        report_assumed_source_kinds(&mut self.report, &prereqs.design_parameters);
        report_unparsed_parameter_owners(
            &mut self.report,
            &prereqs.design_parameter_owner_unparsed,
        );
        self.report
            .losses
            .extend(prereqs.design_superseded_scope_envelopes.losses());
        self.report
            .losses
            .extend(prereqs.design_component_occurrence_losses.iter().cloned());
        self.report.losses.extend(
            crate::design::decode::components::superseded_occurrences_loss(
                &prereqs.design_superseded_component_occurrences,
            ),
        );
        self.report.losses.extend(
            crate::design::decode::components::ambiguous_current_poses_loss(
                &prereqs.design_ambiguous_current_poses,
            ),
        );
        self.report.losses.extend(
            crate::design::decode::components::unbound_naming_spaces_loss(
                &prereqs.design_unbound_component_naming_spaces,
            ),
        );
        let path = self.decode_products(path, &mut prereqs, material_assets)?;
        let design = self.decode_design_state(&path, &mut prereqs)?;
        self.finalize(path, prereqs, design)
    }

    fn decode_design_state(
        &mut self,
        path: &FinalizePath,
        prereqs: &mut prereqs::ProductPrereqs,
    ) -> Result<DesignState, CodecError> {
        if self.ctx.depth() < DecodeDepth::Design {
            if self.cuts_design_intent(path, prereqs)? {
                if !self.joints.is_empty() {
                    self.report.source_holds(ArenaClass::Design);
                    self.joints.clear();
                }
                self.note_undecoded_design();
                self.project_scope_images(prereqs)?;
                return Ok(DesignState::Absent);
            }
            self.report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                DecodeDepth::Design,
                self.report.transfer.geometry_transferred(),
            );
        }
        let charged = |error: &CodecError| (Cause::Unreadable.of(error), error.to_string());
        let unread_timelines = prereqs.design_feature_timelines.as_ref().err().map(charged);
        let (failure_cause, failure) = match unread_timelines {
            None => match self.decode_design_intent(path, prereqs) {
                Ok(design) => {
                    return Ok(DesignState::Projected(Box::new(self.merge_design(design))));
                }
                Err(error) if error.is_fatal() || self.ctx.resource_refusal().is_some() => {
                    return Err(error);
                }
                Err(error) => charged(&error),
            },
            Some(unread) => match self.ctx.resource_refusal() {
                Some(limit) => return Err(CodecError::ResourceLimit(limit)),
                None => unread,
            },
        };
        let code = match failure_cause {
            Cause::Unreadable => F3dLossCode::DesignIntentUnreadable,
            Cause::Undecoded => F3dLossCode::DesignIntentUndecoded,
        };
        self.report.losses.push(code.note(format!(
            "Design intent was dropped because its decoding failed, so the dimension-companion and configuration reports were not produced: {failure}"
        )));
        self.give_up_design_sources(failure_cause, &failure)?;
        self.native.design_intent_failures.push(
            cadmpeg_f3d_native::records::design_intent::DesignIntentFailure {
                id: cadmpeg_f3d_native::ids::DESIGN_INTENT_FAILURE_ID.to_owned(),
                reason: failure,
            },
        );
        self.note_undecoded_design();
        Ok(DesignState::Absent)
    }

    fn give_up_design_sources(&mut self, cause: Cause, failure: &str) -> Result<(), CodecError> {
        let error = || cause.error(format!("design intent was not decoded: {failure}"));
        let scan = self.scan;
        for entry in &scan.entries {
            if scan.is_design_stream(entry, ContainerRole::Bulkstream)
                || scan.is_design_asset_entry(entry, ContainerRole::DesignConfig)
            {
                self.given_up.extend(scan.give_up_entry_holding(
                    self.ctx,
                    &entry.name,
                    &[ArenaClass::Design],
                    cause,
                    error(),
                )?);
            }
        }
        for brep in container::history_breps(scan) {
            let start = scan.with_entry_bytes(&brep.name, |bytes| {
                Ok(crate::history::partition_start(bytes)
                    .filter(|_| !brep.empty_history)
                    .map(|start| (start, bytes.len())))
            })?;
            let Some((start, len)) = start else {
                continue;
            };
            self.given_up.push(scan.give_up_entry_span(
                self.ctx,
                &brep.name,
                design_intent::HISTORY_PART,
                start..len,
                [ArenaClass::Design],
                (cause, error()),
            )?);
        }
        Ok(())
    }

    fn note_undecoded_design(&mut self) {
        if source_has_design_records(self.scan) {
            self.untyped
                .insert(cadmpeg_core::decode::ArenaClass::Design);
        }
    }

    fn note_uninterpreted_design(&mut self) {
        let stated_pastes = stated_paste_objects(&self.native.design_parameter_scopes);
        let uninterpreted_scope = self.native.design_parameter_scopes.iter().any(|scope| {
            scope.payload().is_uninterpreted() && !is_stated_paste(&stated_pastes, scope)
        });
        if uninterpreted_scope
            || self
                .native
                .sketch_curve_identities
                .iter()
                .any(|curve| curve.geometry.is_none())
            || self
                .native
                .asm_histories
                .iter()
                .any(|history| history.binding_budget_exceeded)
        {
            self.untyped
                .insert(cadmpeg_core::decode::ArenaClass::Design);
        }
    }

    fn cuts_design_intent(
        &self,
        path: &FinalizePath,
        prereqs: &prereqs::ProductPrereqs,
    ) -> Result<bool, CodecError> {
        if matches!(
            self.report_scope,
            crate::report::ReportScope::ArchiveMember { design: true, .. }
        ) {
            return Ok(false);
        }
        let FinalizePath::Bodyless(inputs) = path else {
            return Ok(true);
        };
        let has_body_source = inputs.mesh_projection.count != 0
            || container::design_breps(self.scan).next().is_some()
            || container::text_brep_names(self.scan).next().is_some()
            || !prereqs.design_body_bindings.is_empty()
            || !prereqs.design_body_members.is_empty();
        if has_body_source {
            return Ok(true);
        }
        let kind = crate::xref::document_kind(
            self.ctx,
            self.scan,
            prereqs.xref_table(),
            inputs.model_body_maps_empty,
        )?;
        Ok(kind == DocumentKind::Assembly)
    }

    fn project_scope_images(
        &mut self,
        prereqs: &prereqs::ProductPrereqs,
    ) -> Result<(), CodecError> {
        if prereqs.feature_timelines().is_none() {
            return Ok(());
        }
        match design_intent::decode_scope_images(
            self.ctx,
            self.scan,
            prereqs,
            &self.ir.model.assets,
        ) {
            Ok(design_intent::ProjectedImages {
                assets,
                losses,
                decals,
            }) => {
                self.native.design_decal_images = decals;
                self.ir.model.assets.extend(assets);
                self.report.losses.extend(losses);
                Ok(())
            }
            Err(error) if error.is_fatal() || self.ctx.resource_refusal().is_some() => Err(error),
            Err(_) => Ok(()),
        }
    }

    fn decode_product_prereqs(
        &mut self,
        path: &SessionPath,
        pending: Option<PendingBeside>,
    ) -> Result<BesidePrereqs, CodecError> {
        let design_body_bindings = match path {
            SessionPath::Geometry(_) => std::mem::take(&mut self.native.design_body_bindings),
            SessionPath::Bodyless { .. } => {
                crate::design::decode::body::decode_design_body_bindings(
                    self.ctx,
                    self.scan,
                    None,
                    &self.native.body_native_keys,
                    &std::collections::BTreeSet::new(),
                )?
            }
        };
        let allowance = self.ctx.retained_allowance();
        let mode = prereq_mode(self.ctx, self.scan, &self.report_scope);
        let BesidePrereqs {
            mut prereqs,
            material_assets,
            decode_digest,
        } = match pending {
            Some(PendingBeside::Direct(fork)) if self.ctx.commit_fork(&fork) => fork.value,
            Some(PendingBeside::Trace(beside, trace)) if self.ctx.accept_trace(&trace) => beside,
            _ => decode_beside(self.ctx, self.scan, mode)?,
        };
        prereqs.history_retained_allowance = allowance;
        prereqs.design_body_bindings = design_body_bindings;
        self.decode_digest = decode_digest;
        self.given_up.append(&mut prereqs.given_up);
        Ok(BesidePrereqs {
            prereqs,
            material_assets,
            decode_digest: None,
        })
    }

    fn decode_design_intent(
        &self,
        path: &FinalizePath,
        prereqs: &mut prereqs::ProductPrereqs,
    ) -> Result<design_intent::DesignOutputs, CodecError> {
        let model = &self.ir.model;
        let geometry = &self.ir.geometry;
        if self.ctx.depth() == DecodeDepth::Design && !self.ctx.wants(Product::ModelingHistory) {
            return design_intent::decode_non_history_design_intent(
                self.ctx,
                self.scan,
                prereqs,
                &model.assets,
            );
        }
        let outputs = design_intent::decode(design_intent::DesignInputs {
            ctx: self.ctx,
            scan: self.scan,
            prereqs,
            products: design_intent::DesignProducts {
                occurrences: &model.occurrences,
                definitions: &model.product_definitions,
            },
            geometry: design_intent::DesignGeometry {
                body_keys: &self.native.body_native_keys,
                primary_brep: match path {
                    FinalizePath::Geometry(index) => Some(&index.primary_model_brep_name),
                    FinalizePath::Bodyless(_) => None,
                },
                bodies: &geometry.bodies,
                faces: &geometry.faces,
                surfaces: &geometry.surfaces,
                subds: &geometry.subds,
                assets: &model.assets,
                tolerances: &self.ir.tolerances,
                persistent_subentity_tags: &self.native.persistent_subentity_tags,
                replaced_subentity_tags: &self.replaced_subentity_tags,
                path: match path {
                    FinalizePath::Geometry(_) => design_intent::DesignPath::Geometry,
                    FinalizePath::Bodyless(_) => design_intent::DesignPath::Bodyless,
                },
            },
        })?;
        if let Some(limit) = self.ctx.resource_refusal() {
            return Err(limit.into());
        }
        Ok(outputs)
    }

    fn merge_design(
        &mut self,
        design: design_intent::DesignOutputs,
    ) -> design_intent::DesignNative {
        let design_intent::DesignOutputs {
            native,
            assets,
            tail_nodes,
            sketches,
            losses,
            mut given_up,
        } = design;
        self.report.losses.extend(losses);
        self.given_up.append(&mut given_up);
        self.ir.model.assets.extend(assets);
        self.sketches = sketches;
        self.tail_nodes = tail_nodes;
        native
    }

    fn decode_products(
        &mut self,
        path: SessionPath,
        prereqs: &mut prereqs::ProductPrereqs,
        material_assets: materials::DecodedMaterialAssets,
    ) -> Result<FinalizePath, CodecError> {
        let scan = self.scan;
        let act = self
            .prefetched_act
            .take()
            .unwrap_or_else(|| crate::act::decode(scan));
        for (stream, error) in act.unread {
            let cause = Cause::Unreadable.of(&error);
            self.given_up
                .extend(scan.give_up_entry(self.ctx, &stream, cause, error)?);
        }
        self.given_up
            .extend(crate::design::decode::record::give_up_frames(
                self.ctx,
                scan,
                act.given_up,
            )?);
        self.native.act_entities = act.entities;
        self.native.act_guids = act.guids;
        self.native.act_registry_channels = act.registry_channels;
        self.native.act_component_links = act.component_links;
        self.native.act_table_references = act.table_references;

        let occurrence_appearances;
        let placeholders;
        let finalize_path = match path {
            SessionPath::Geometry(geometry_path) => {
                let GeometrySessionPath { index } = *geometry_path;
                let materials = materials::bind_with_body_bindings(
                    material_assets,
                    &self.native.act_entities,
                    &prereqs.design_material_assignments,
                    &prereqs.design_body_bindings,
                )?;
                let decoded_appearances = materials.decoded_appearances();
                if materials.untyped_distance_properties != 0 {
                    self.untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
                }
                report_untyped_material_distances(
                    &mut self.report,
                    materials.untyped_distance_properties,
                    &materials.untyped_distance_textures,
                );
                self.given_up.extend(materials.given_up);
                occurrence_appearances = materials.occurrence_appearances;
                placeholders = materials.placeholders;
                self.ir.model.appearances = materials.appearances;
                self.ir.model.appearance_bindings = materials.bindings;
                self.ir.model.physical_materials = materials.physical_materials;
                self.ir.model.mass_properties = materials.mass_properties;
                let face_losses = resolve_face_appearance_bindings(
                    &mut self.ir,
                    &materials.face_assignments,
                    &placeholders,
                )?;
                let name_losses = apply_body_presentation_names_map(
                    &mut self.ir,
                    &materials.body_presentation_names,
                    &prereqs.design_body_bindings,
                );
                self.ir
                    .model
                    .appearance_bindings
                    .sort_by(|a, b| a.id.cmp(&b.id));
                reconcile_appearance_loss(
                    &mut self.report,
                    &self.ir,
                    materials.has_topology_assignments,
                    decoded_appearances,
                );
                self.report.losses.extend(materials.losses);
                self.report.losses.extend(face_losses);
                self.report.losses.extend(unread_face_appearance_loss(
                    &self.ir,
                    &materials.unread_faces,
                ));
                self.report.losses.extend(name_losses);
                annotate_docstruct(
                    self.ctx,
                    &mut self.source_attributes,
                    &mut self.given_up,
                    scan,
                )?;
                match &prereqs.xref {
                    Ok(Some(table)) => {
                        report_xref_placement_failures(&mut self.report, table);
                        report_xref_placement_overrides(&mut self.report, table);
                    }
                    Ok(None) => {}
                    Err(failure) => self.given_up.extend(failure.give_up(self.ctx, self.scan)?),
                }
                FinalizePath::Geometry(index)
            }
            SessionPath::Bodyless {
                untransferred_brep,
                mesh_projection,
                model_body_maps_empty,
                model_body_maps_explicitly_empty,
            } => {
                let decoded_materials = materials::bind_with_body_bindings(
                    material_assets,
                    &self.native.act_entities,
                    &prereqs.design_material_assignments,
                    &[],
                )?;
                let decoded_appearances = decoded_materials.decoded_appearances();
                if decoded_materials.untyped_distance_properties != 0 {
                    self.untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
                }
                report_untyped_material_distances(
                    &mut self.report,
                    decoded_materials.untyped_distance_properties,
                    &decoded_materials.untyped_distance_textures,
                );
                self.given_up.extend(decoded_materials.given_up);
                occurrence_appearances = decoded_materials.occurrence_appearances;
                placeholders = decoded_materials.placeholders;
                self.ir.model.appearances = decoded_materials.appearances;
                self.ir.model.appearance_bindings = decoded_materials.bindings;
                self.ir.model.physical_materials = decoded_materials.physical_materials;
                self.ir.model.mass_properties = decoded_materials.mass_properties;
                annotate_docstruct(
                    self.ctx,
                    &mut self.source_attributes,
                    &mut self.given_up,
                    scan,
                )?;
                if let Some(table) = prereqs.xref_table() {
                    report_xref_placement_failures(&mut self.report, table);
                    report_xref_placement_overrides(&mut self.report, table);
                }
                FinalizePath::Bodyless(DeferredBodylessInputs {
                    untransferred_brep,
                    model_body_maps_empty,
                    model_body_maps_explicitly_empty,
                    has_appearance: decoded_materials.has_topology_assignments,
                    decoded_appearances,
                    material_losses: decoded_materials.losses,
                    mesh_projection,
                })
            }
        };

        let local_components = crate::design::decode::components::decode_local_components(
            scan,
            &prereqs.design_component_naming_spaces,
        )?;
        self.report
            .losses
            .extend(crate::design::decode::components::revised_definitions_loss(
                &local_components,
            ));
        self.report
            .losses
            .extend(crate::design::decode::components::unbound_roots_loss(
                &local_components,
            ));
        self.report
            .losses
            .extend(crate::design::decode::components::ambiguous_roots_loss(
                &local_components,
            ));
        self.report.losses.extend(
            crate::design::decode::components::ambiguous_cluster_roots_loss(&local_components),
        );
        crate::design::components::paths::mark_superseded(
            &mut prereqs.design_component_occurrences,
            &prereqs.design_component_paths,
            &local_components,
        );
        let bodies = finalize_path.component_bodies(
            &self.ir.geometry.bodies,
            declares_current_body(&prereqs.design_body_bindings, &prereqs.design_body_members)
                || container::text_brep_names(scan).next().is_some(),
            scan,
        );
        let hidden_bodies = self
            .native
            .body_visibilities
            .iter()
            .filter(|visibility| !visibility.visible)
            .map(|visibility| visibility.body.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let local_sources = crate::design::components::LocalComponentSources {
            scopes: &prereqs.design_parameter_scopes,
            occurrences: &prereqs.design_component_occurrences,
            paths: &prereqs.design_component_paths,
            components: &local_components,
            hidden_bodies: Some(&hidden_bodies),
            body_bindings: &prereqs.design_body_bindings,
            bodies: bodies.as_ref(),
            limits: self.ctx.policy().limits,
        };
        let local = crate::design::components::project_local_components_with_types(
            &local_sources,
            &prereqs.design_types,
        )?;
        self.superseded_poses = crate::design::components::paths::superseded_poses(
            &prereqs.design_component_paths,
            &prereqs.design_component_occurrences,
            &local_components,
        );
        self.history_owners = crate::design::components::history_pair_owners(
            &prereqs.design_body_bindings,
            &local_components,
            bodies.as_ref(),
        );
        let external = match prereqs.xref_table() {
            Some(table) => Some(crate::xref_compose::project_occurrences(
                table,
                &local_sources,
                &local.occurrences,
            )?),
            None => None,
        };
        if let Ok(Some(table)) = &mut prereqs.xref {
            crate::xref_compose::superseded::mark(
                &mut table.references,
                &local_sources,
                &local.occurrences,
                &mut self.report.losses,
            );
            crate::xref_compose::superseded::mark_nested_paths(
                scan,
                &mut table.references,
                prereqs
                    .design_feature_timelines
                    .as_deref()
                    .unwrap_or_default(),
                &prereqs.design_parameter_scopes,
            )?;
        }
        if let (Some(table), Some(external)) = (prereqs.xref_table(), &external) {
            self.insertion_frames = InsertionFrames::collect(table, &external.at_current_pose);
        }
        let external_losses = crate::tree::assemble(
            &mut self.ir.model,
            crate::tree::Projected {
                definitions: local.definitions,
                occurrences: local.occurrences,
                placements: local.placements,
            },
            external,
        );
        let history_back_owners =
            crate::design::decode::component_bodies::history_back_reference_owners(
                self.ctx,
                self.scan,
                &prereqs.design_body_bindings,
            )?;
        crate::design::components::attach_history_container_owners(
            &mut self.history_owners,
            &prereqs.design_body_bindings,
            &history_back_owners,
            &local_components,
            &self.ir.model.product_definitions,
        );
        self.report.losses.extend(external_losses);
        let has_assembly = self.ir.model.product_definitions.len() > 1
            || self.ir.model.occurrences.len() > 1
            || !prereqs.design_component_occurrences.is_empty()
            || self.native.act_component_links.len() > 1
            || local_components
                .values()
                .map(|components| components.roots.len())
                .sum::<usize>()
                > 1;
        self.report
            .losses
            .extend(crate::design::components::state_component_properties(
                &mut self.ir.model,
                &local_components,
            ));
        let placed_components = has_assembly.then(|| {
            act_roles::PlacedComponents::new(
                &local_components,
                &prereqs.design_component_occurrences,
            )
        });
        let unresolved_links = self
            .native
            .act_component_links
            .iter()
            .filter(|link| {
                placed_components.as_ref().is_some_and(|placed| {
                    !placed.resolves(link.stream(), link.references.tracked_entity)
                })
            })
            .map(|link| link.id().as_str())
            .collect::<NamedRecords>();
        push_named(
            &mut self.report.losses,
            F3dLossCode::ActComponentLinkUnresolved,
            &unresolved_links,
            "ACT component link(s) were retained natively without a resolved product-structure role.",
        );

        crate::xref_compose::state_file_identity(
            &mut self.ir.model,
            prereqs.xref_table(),
            self.scan.manifest_lineage_urn.as_deref(),
        );
        let parents = crate::tree::parent_ids(
            &self.ir.model.product_definitions,
            &self.ir.model.occurrences,
        );
        let hidden = crate::design::decode::hidden_occurrences::apply_hidden_occurrences(
            &mut self.ir.model.occurrences,
            &parents,
            &prereqs.design_component_occurrences,
            prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            &prereqs.design_hidden_occurrences,
            &local_components,
        );
        self.report.losses.extend(hidden.losses());
        let unstated = materials::occurrences::bind(
            &mut self.ir,
            &parents,
            &crate::design::decode::hidden_occurrences::carrier_records(
                &prereqs.design_component_occurrences,
                prereqs
                    .xref_table()
                    .map_or(&[], |table| table.references.as_slice()),
            ),
            &occurrence_appearances,
            &placeholders,
            materials::occurrences::MAX_BOUND_INSTANCES,
        );
        materials::identifiers::uncover(&mut self.ir, &placeholders);
        self.report.losses.extend(unstated.losses());
        self.report
            .losses
            .extend(crate::design::decode::removed_occurrences::apply_removals(
                &mut self.ir.model.occurrences,
                &parents,
                &prereqs.design_component_occurrences,
                prereqs
                    .xref_table()
                    .map_or(&[], |table| table.references.as_slice()),
                crate::design::decode::removed_occurrences::decode_removals(
                    self.scan,
                    &prereqs.design_parameter_scopes,
                    prereqs.feature_timelines().unwrap_or_default(),
                )?,
                &local_components,
                &mut self.removed_occurrences,
            ));
        self.report.losses.extend(local.losses);
        if matches!(finalize_path, FinalizePath::Geometry(_)) {
            self.report.losses.extend(apply_body_opacities(
                &mut self.ir,
                &self.native.body_visibilities,
            ));
        }
        let mut component_inserts = crate::design::components::ComponentInserts::decide(
            &prereqs.design_parameter_scopes,
            prereqs.order_records(),
            prereqs
                .xref_table()
                .map(|table| table.references.as_slice())
                .unwrap_or_default(),
        );
        component_inserts.bind_external_paths(
            prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            &self.ir.model.occurrences,
        );
        let (unresolved_definitions, unresolved_component_inserts) =
            component_inserts.unresolved_occurrences()?;
        self.ir
            .model
            .product_definitions
            .extend(unresolved_definitions);
        for occurrence in &unresolved_component_inserts {
            crate::tree::place_top_level(&mut self.ir.model, occurrence.id.clone());
        }
        self.ir
            .model
            .occurrences
            .extend(unresolved_component_inserts);
        self.report.losses.extend(component_inserts.losses());
        self.report
            .losses
            .extend(crate::design::components::suppressed::state(
                &mut self.ir.model.occurrences,
                &crate::design::components::suppressed::Sources {
                    scopes: &prereqs.design_parameter_scopes,
                    timelines: prereqs.feature_timelines().unwrap_or_default(),
                    types: &prereqs.design_types,
                    groups: &prereqs.design_new_components,
                    carriers: &prereqs.design_component_occurrences,
                    references: prereqs
                        .xref_table()
                        .map_or(&[], |table| table.references.as_slice()),
                },
            ));
        if geometry_only(self.ctx, self.scan, &self.report_scope) {
            prereqs.design_new_components.clear();
            return Ok(finalize_path);
        }
        let occurrence_paths = crate::design::components::paths::LocalOccurrencePaths::new(
            &prereqs.design_component_occurrences,
            prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            &self.ir.model.product_definitions,
            &self.ir.model.occurrences,
            &prereqs.design_parameter_scopes,
        );
        self.report.losses.extend(
            crate::design::assembly::separate_joint::withhold_unprojected(
                &mut prereqs.design_parameter_scopes,
                &occurrence_paths,
            ),
        );
        let mut joints = crate::design::assembly::project_assembly_joints_with_paths(
            &prereqs.design_parameter_scopes,
            &prereqs.design_component_occurrences,
            &component_inserts,
            &prereqs.design_joint_motions,
            &occurrence_paths,
            &prereqs.design_component_naming_spaces,
        );
        self.report
            .losses
            .extend(joints.take_losses(self.ctx.depth()));
        self.joints = joints.joints;
        self.report
            .losses
            .extend(crate::design::decode::joint_motion::assumed_motion_loss(
                &prereqs.design_parameter_scopes,
                &prereqs.design_joint_motions,
                &prereqs.design_unbound_motions,
                &self.joints,
            ));
        self.report
            .losses
            .extend(crate::design::decode::joint_motion::motion_record_loss(
                &prereqs.design_ungrammatical_motions,
            ));
        self.report
            .losses
            .extend(crate::design::decode::joint_motion::unnamed_motion_loss(
                &prereqs.design_unnamed_motions,
            ));
        self.report
            .losses
            .extend(crate::design::decode::joint_motion::external_motion_loss(
                &prereqs.design_external_motions,
            ));
        let joint_placed = crate::design::assembly::joint_placed_identity_occurrences(
            &self.ir.model.occurrences,
            self.joints
                .iter()
                .flat_map(|joint| &joint.connectors)
                .map(|connector| &connector.operand.container),
        );
        self.report
            .losses
            .extend(crate::design::assembly::joint_placed_occurrence_loss(
                joint_placed,
            ));
        Ok(finalize_path)
    }

    fn finalize(
        mut self,
        path: FinalizePath,
        prereqs: prereqs::ProductPrereqs,
        design: DesignState,
    ) -> Result<AuthoredDecoded, CodecError> {
        let scan = self.scan;
        let ctx = self.ctx;
        let history = ctx.depth() < DecodeDepth::Design || ctx.wants(Product::ModelingHistory);
        let geometry = match path {
            FinalizePath::Geometry(index) => {
                if let (true, DesignState::Projected(design)) = (history, &design) {
                    report_unresolved_dimension_companions(
                        &mut self.report,
                        &unresolved_dimension_companions(
                            &DimensionCompanionSources::new(&prereqs, design),
                            &self.sketches,
                        ),
                    );
                }
                if let Ok(Some(table)) = prereqs.store(&mut self.native) {
                    self.native.derived_references = table.derived_references;
                    self.native.xref_designs = table.designs;
                    self.native.xref_references = table.references;
                }
                if let DesignState::Projected(mut design) = design {
                    let tails = std::mem::take(&mut design.body_history_tails);
                    self.scope_histories = std::mem::take(&mut design.scope_histories);
                    self.parameters = std::mem::take(&mut design.parameters);
                    let outputs = std::mem::take(&mut design.outputs);
                    let roots_unbound = std::mem::take(&mut design.configuration_roots_unbound);
                    design.store(&mut self.native);
                    attach_design(
                        scan,
                        &mut self.native,
                        &crate::history::owners::AttachInputs {
                            sketches: &self.sketches,
                            parameters: &self.parameters,
                            scope_histories: &self.scope_histories,
                            outputs: &outputs,
                            history_owners: &self.history_owners,
                        },
                        &self.ir,
                        &mut self.report.losses,
                    )?;
                    report_unresolved_configuration_rules(
                        &mut self.report,
                        &self.native.design_configurations,
                        &roots_unbound,
                    );
                    self.report
                        .losses
                        .extend(crate::history::body_history_tail::losses(
                            &tails,
                            &self.ir.model.product_definitions,
                        ));
                    if history {
                        report_design_projection_gaps(
                            &mut self.report,
                            &self.native,
                            &self.sketches,
                        );
                    }
                }
                Some(index)
            }
            FinalizePath::Bodyless(mut inputs) => {
                let unresolved_companions = match &design {
                    _ if !history => NamedRecords::default(),
                    DesignState::Projected(design) => unresolved_dimension_companions(
                        &DimensionCompanionSources::new(&prereqs, design),
                        &self.sketches,
                    ),
                    DesignState::Absent => NamedRecords::default(),
                };
                let xref = prereqs.store(&mut self.native);
                let projected = match design {
                    DesignState::Projected(design) => {
                        let roots_unbound = design.configuration_roots_unbound.clone();
                        (self.scope_histories, self.parameters) = store_bodyless_design(
                            scan,
                            *design,
                            &mut self.native,
                            &self.sketches,
                            &self.ir,
                            &mut self.report.losses,
                        )?;
                        report_unresolved_configuration_rules(
                            &mut self.report,
                            &self.native.design_configurations,
                            &roots_unbound,
                        );
                        true
                    }
                    DesignState::Absent => false,
                };
                apply_bodyless_material_losses(&mut self.report, &self.ir, &mut inputs);
                let mesh_projection = inputs.mesh_projection;
                if projected && history {
                    report_design_projection_gaps(&mut self.report, &self.native, &self.sketches);
                }
                ctx.admit_entities(
                    u64_from_index(self.ir.entity_count()),
                    &mut self.admitted_entities,
                    "admit F3D entities",
                )?;
                let kind = classify_references(
                    self.ctx,
                    &mut self.report,
                    scan,
                    xref.as_ref().ok().and_then(Option::as_ref),
                    inputs.model_body_maps_empty,
                )?;
                let brep_streams = container::design_breps(scan).count();
                let holds_past_bodies_only = !self.native.design_body_bindings.is_empty()
                    && !declares_current_body(
                        &self.native.design_body_bindings,
                        &self.native.design_body_members,
                    );
                apply_carrier_classification(
                    &mut self.report,
                    inputs.untransferred_brep,
                    &DesignCarriers {
                        decoded_meshes: mesh_projection.count,
                        unjoined_mesh_containers: mesh_projection.unjoined,
                        paramesh_entries: container::paramesh_entries(scan).count(),
                        brep_entries: container::brep_entries(scan).count(),
                        current_brep_streams: if holds_past_bodies_only {
                            0
                        } else {
                            brep_streams
                        },
                        selected_brep_streams: if inputs.model_body_maps_empty {
                            0
                        } else {
                            brep_streams
                        },
                        model_body_maps_explicitly_empty: inputs.model_body_maps_explicitly_empty,
                        text_brep_streams: container::text_brep_names(scan).count(),
                        declared_bodies: self
                            .native
                            .design_body_bindings
                            .len()
                            .checked_add(if inputs.model_body_maps_explicitly_empty {
                                0
                            } else {
                                self.native.design_body_members.len()
                            })
                            .ok_or_else(|| {
                                CodecError::malformed("F3D declared body count overflow")
                            })?,
                        sketch_entities: self
                            .sketches
                            .entities
                            .len()
                            .checked_add(self.sketches.spatial_entities.len())
                            .ok_or_else(|| {
                                CodecError::malformed("F3D sketch entity count overflow")
                            })?,
                        reference_images: self.native.design_canvas_images.len(),
                        rolled_back_scopes: self
                            .native
                            .design_parameter_scopes
                            .iter()
                            .filter(|scope| scope.tail_flags.is_some_and(|flags| flags.rolled_back))
                            .count(),
                        design_records: self.native.geometry_record_count(),
                        xref_unparsed: xref.is_err(),
                        design_decoded: projected
                            && scan.entries.iter().any(|entry| {
                                scan.is_design_stream(
                                    entry,
                                    cadmpeg_core::container::ContainerRole::Metastream,
                                )
                            }),
                    },
                    kind,
                );
                report_unresolved_dimension_companions(&mut self.report, &unresolved_companions);
                match xref {
                    Ok(Some(table)) => {
                        self.native.derived_references = table.derived_references;
                        self.native.xref_designs = table.designs;
                        self.native.xref_references = table.references;
                    }
                    Ok(None) => {}
                    Err(failure) => self.given_up.extend(failure.give_up(self.ctx, self.scan)?),
                }
                None
            }
        };

        if geometry.is_some() {
            let entity_count = u64_from_index(self.ir.entity_count())
                .checked_add(u64_from_index(self.joints.len()))
                .ok_or_else(|| CodecError::malformed("F3D entity count overflow"))?;
            ctx.admit_entities(
                entity_count,
                &mut self.admitted_entities,
                "admit F3D entities",
            )?;
        }
        self.note_uninterpreted_design();
        let has_geometry = geometry.is_some();
        let brep_records = geometry.map(|index| index.annotation_records);
        let namespace = self.ir.native.own_mut(self.token);
        let annotations = if ctx.wants_native("f3d") {
            let mut f3d_namespace = std::mem::take(namespace);
            let compact = self.native_compact;
            let (stored, annotations) = cadmpeg_f3d_native::scoped::scope(|scope| {
                let ir = &self.ir;
                let sketches = &self.sketches;
                let native = &self.native;
                let unknowns = &self.unknowns;
                let handle = scope.spawn(move || {
                    populate_annotations_filtered(
                        ir,
                        sketches,
                        scan,
                        native,
                        brep_records.as_deref(),
                        unknowns,
                        compact,
                    )
                });
                let stored =
                    self.native
                        .store_decoded_with_filter(ctx, &mut f3d_namespace, |arena| {
                            compact.keep_arena(arena)
                        });
                let annotations = handle
                    .join()
                    .unwrap_or_else(|_| Err(CodecError::malformed("annotation thread failed")));
                (stored, annotations)
            });
            stored?;
            *self.ir.native.own_mut(self.token) = f3d_namespace;
            annotations?
        } else {
            self.native.store_projection_inputs(
                ctx,
                namespace,
                matches!(
                    self.report_scope,
                    crate::report::ReportScope::ArchiveMember { .. }
                ),
                !self.joints.is_empty()
                    || !self.ir.model.occurrences.is_empty()
                    || self
                        .ir
                        .model
                        .assets
                        .iter()
                        .any(|asset| asset.native_ref.is_some()),
                |arena| {
                    crate::design_v11::records::Records::reads(arena)
                        || (arena == DELTA_STATES && ctx.wants(Product::StoredStates))
                },
            )?;
            if !has_geometry {
                self.unknowns.clear();
            }
            derived_only_annotations(
                &self.ir,
                &self.sketches,
                scan,
                &self.native,
                brep_records.as_deref(),
            )?
        };
        let mut admitted_entities = self.admitted_entities;
        decode_result(
            ctx,
            scan,
            self.report_scope,
            self.ir,
            self.report,
            RetainedArtifacts {
                token: self.token,
                given_up: self.given_up,
                annotations,
                unknowns: self.unknowns,
                untyped: self.untyped,
                source_attributes: self.source_attributes,
                scope_histories: self.scope_histories,
                parameters: self.parameters,
                history_owners: self.history_owners,
                superseded_poses: self.superseded_poses,
                insertion_frames: self.insertion_frames,
                sketches: self.sketches,
                tail_nodes: self.tail_nodes,
                joints: self.joints,
                records: {
                    let mut records = crate::design_v11::records::Records::from(self.native);
                    records.removed_occurrences = self.removed_occurrences;
                    if ctx.wants(Product::StoredStates) {
                        records.lost_references =
                            crate::design::decode::operands::lost_references::LostReferences::read(
                                scan,
                            )?;
                        records.failed_steps =
                            crate::design::decode::operands::failed_steps::FailedSteps::read(
                                scan,
                                &records.design_parameter_scopes,
                            )?;
                    }
                    records
                },
                native_compact: self.native_compact,
                decode_digest: self.decode_digest,
            },
            &mut admitted_entities,
        )
    }
}

pub(crate) struct StandalonePrepared<'a> {
    decoded: AuthoredDecoded,
    body_tails: ProjectionTails,
    histories: Result<crate::design_v11::states::HistoryBreps<'a>, CodecError>,
    annotation_streams: std::collections::HashMap<String, StreamHandle>,
    history_pool: std::sync::Arc<crate::archive_pool::HistoryArchivePool>,
    held_assets: Option<std::collections::BTreeSet<String>>,
}

/// The Design asset of the one document in `scan`, in lowercase.
fn own_asset(scan: &ContainerScan<'_>) -> Option<std::collections::BTreeSet<String>> {
    let asset = scan.design_asset_guid()?;
    Some(std::iter::once(asset.to_ascii_lowercase()).collect())
}

pub(crate) fn start_standalone<'h>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    buffers: &mut container::ProjectionBuffers<'_, 'h>,
    full_native: bool,
) -> Result<StandalonePrepared<'h>, CodecError> {
    let mut decoded = standalone(
        std::mem::take(&mut buffers.solved),
        ctx,
        token,
        scan,
        if full_native {
            NativeCompact::Off
        } else {
            NativeCompact::Standalone
        },
    )?;
    let body_tails = projection_tails(ctx, scan, &mut decoded);
    decoded.records.compact_histories(
        body_tails.as_deref().unwrap_or(&[]),
        Some(&decoded.scope_histories),
    );
    let histories = if ctx.wants(cadmpeg_core::decode::Product::StoredStates) {
        crate::design_v11::states::HistoryBreps::from_scan(scan, &buffers.breps, &decoded.records)
    } else {
        Ok(crate::design_v11::states::HistoryBreps::default())
    };
    buffers.breps.clear();
    let annotation_streams = if full_native {
        std::collections::HashMap::new()
    } else {
        scan.entries
            .iter()
            .map(|entry| {
                let name = stream_name(&entry.name);
                (name.as_str().to_owned(), StreamHandle::new(name))
            })
            .collect()
    };
    Ok(StandalonePrepared {
        decoded,
        body_tails,
        histories,
        annotation_streams,
        history_pool: std::sync::Arc::clone(scan.history_pool()),
        held_assets: own_asset(scan),
    })
}

pub(crate) fn finish_standalone(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    source_image: &[u8],
    prepared: StandalonePrepared<'_>,
    full_native: bool,
) -> Result<Decoded, CodecError> {
    let StandalonePrepared {
        decoded,
        body_tails,
        histories,
        annotation_streams,
        history_pool,
        held_assets,
    } = prepared;
    let pre_compact: Option<PreCompactHook> =
        (!full_native).then_some(compact_root_source_backed_for_states);
    let mut decoded = crate::archive_pool::with_active_pool(&history_pool, "", || {
        project_document(
            ctx,
            token,
            decoded,
            body_tails,
            crate::design_v11::states::HistorySource::Standalone(&histories),
            held_assets.as_ref(),
            pre_compact,
        )
    })?;
    drop(histories);
    drop(history_pool);
    decoded.clear_projection_inputs();
    let retain_image = (ctx.wants_native("f3d")
        || ctx.wants(Product::ModelingHistory)
        || ctx.wants(Product::StoredStates))
    .then_some((source_image, None));
    decoded.finalize_and_retain_image(ctx, retain_image)?;
    if !full_native {
        compact_source_backed_native_with_streams(
            token,
            &mut decoded.ir,
            &mut decoded.source_fidelity,
            Some(&annotation_streams),
        );
    }
    Ok(decoded.into_decoded())
}

pub(crate) fn decode_scanned_single(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
) -> Result<Decoded, CodecError> {
    let mut decoded = standalone(
        std::collections::BTreeMap::new(),
        ctx,
        token,
        scan,
        NativeCompact::Off,
    )?;
    let body_tails = projection_tails(ctx, scan, &mut decoded);
    decoded.records.compact_histories(
        body_tails.as_deref().unwrap_or(&[]),
        Some(&decoded.scope_histories),
    );
    let mut decoded =
        crate::archive_pool::with_active_pool(scan.history_pool(), scan.pool_scope(), || {
            project_document(
                ctx,
                token,
                decoded,
                body_tails,
                crate::design_v11::states::HistorySource::Member(scan),
                own_asset(scan).as_ref(),
                None,
            )
        })?;
    decoded.finalize_and_retain_image(
        ctx,
        Some((scan.source_image, scan.source_image_arc.as_ref())),
    )?;
    Ok(decoded.into_decoded())
}

fn standalone(
    solved: std::collections::BTreeMap<String, container::SolvedBytes>,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    native_compact: NativeCompact,
) -> Result<AuthoredDecoded, CodecError> {
    let mut decoded = decode_scanned_document(
        ctx,
        token,
        scan,
        crate::report::ReportScope::Standalone,
        solved,
        native_compact,
    )?;
    joint_descent::bind_standalone_joints(
        ctx,
        token,
        &mut decoded.ir,
        &mut decoded.joints,
        &mut decoded.body.losses,
    )?;
    let poses = crate::xref_compose::operation_pose::collect(
        ctx,
        token,
        scan,
        &decoded.ir,
        &decoded.records.component_paths,
        &mut decoded.body.losses,
    )?;
    if ctx.wants(Product::StoredStates) {
        decoded.records.pose_histories =
            crate::xref::operation_pose::histories(ctx, token, scan, &decoded.ir)?;
    }
    decoded.records.component_paths = Vec::new();
    let frame_transforms = decoded.insertion_frames.transforms(&decoded.ir.model);
    let operations = crate::xref_compose::operation_pose::project_protected(
        ctx,
        token,
        &mut decoded.ir,
        &poses,
        &std::collections::BTreeSet::new(),
        &mut decoded.body.losses,
    )?;
    let posed = crate::xref_compose::own_path::place_with_rigid_groups(
        ctx,
        token,
        &mut decoded.ir,
        &mut decoded.joints,
        (operations, &decoded.superseded_poses),
        &mut decoded.body.losses,
    )?;
    decoded.insertion_frames.charge(
        &decoded.ir.model,
        &frame_transforms,
        &posed,
        &mut decoded.body.losses,
    )?;
    let has_scene =
        crate::scene::collect(ctx, token, scan, &mut decoded.ir, &mut decoded.body.losses)?;
    if has_scene {
        let sources = crate::scene::sources(ctx, token, scan, &decoded.ir)?;
        crate::scene::bind(
            ctx,
            token,
            &mut decoded.ir,
            &sources,
            &std::collections::BTreeMap::new(),
            &mut decoded.body.losses,
        )?;
    }
    let owned = crate::tree::own_once(
        ctx,
        token,
        &mut decoded.ir,
        &mut decoded.joints,
        &mut decoded.records.design_parameter_scopes,
        &std::collections::BTreeMap::new(),
    )?;
    decoded.body.losses.extend(owned.losses);
    let removed = std::mem::take(&mut decoded.records.removed_occurrences);
    decoded
        .records
        .removed_occurrences
        .extend_mapped(&removed, |id| {
            owned
                .renamed
                .get(id)
                .cloned()
                .unwrap_or_else(|| id.to_owned())
        })?;
    let root_identity = crate::tree::state_root_definition(ctx, token, &mut decoded.ir)?;
    decoded.body.losses.extend(root_identity);
    crate::design::decode::units::state_document_units(
        scan,
        &mut decoded.ir,
        &mut decoded.body.losses,
    );
    Ok(decoded)
}

type ProjectionTails =
    Result<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>, CodecError>;

fn projection_tails(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    decoded: &mut AuthoredDecoded,
) -> ProjectionTails {
    if decoded.body.transfer.depth() < DecodeDepth::Design || !ctx.wants(Product::ModelingHistory) {
        return Ok(Vec::new());
    }
    if let Some(nodes) = decoded.tail_nodes.take() {
        return Ok(nodes);
    }
    crate::design::decode::body_reference_tails::decode(ctx, scan).map(|tails| tails.nodes)
}

type PreCompactHook =
    fn(NativeToken, &mut CadIr, Option<&mut cadmpeg_ir::annotations::Annotations>);

fn project_document(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    mut decoded: AuthoredDecoded,
    body_tails: ProjectionTails,
    histories: crate::design_v11::states::HistorySource<'_>,
    held_assets: Option<&std::collections::BTreeSet<String>>,
    pre_compact: Option<PreCompactHook>,
) -> Result<AuthoredDecoded, CodecError> {
    let depth = decoded.body.transfer.depth();
    let mut annotations = std::mem::take(&mut decoded.source_fidelity.annotations);
    let sources = crate::design_v11::Sources {
        body_tails,
        records: &mut decoded.records,
        sketches: &mut decoded.sketches,
        parameters: &mut decoded.parameters,
    };
    let walk = crate::design_v11::Walk {
        histories,
        scope_histories: &decoded.scope_histories,
        history_owners: &decoded.history_owners,
        fidelity: &decoded.source_fidelity,
    };
    let projected = cadmpeg_ir::changes::projection::project_layer(
        ctx,
        &cadmpeg_ir::codec_id!("f3d"),
        &mut decoded.ir,
        &mut decoded.body.losses,
        |ir, losses| {
            crate::design_v11::project(
                ctx,
                token,
                ir,
                depth,
                &std::collections::HashMap::new(),
                crate::design_v11::Reads {
                    scope_joints: &decoded.joints,
                    document: Some(sources),
                    walk: Some(&walk),
                    retain_member_scopes: false,
                    member_scope_histories: None,
                    held_assets,
                    pre_compact,
                    pre_compact_annotations: pre_compact.is_some().then_some(&mut annotations),
                    ..Default::default()
                },
                losses,
            )
        },
    )?
    .unwrap_or_default();
    projected.stated_outputs.note(&mut decoded.body.losses);
    decoded.source_fidelity.annotations = annotations;
    if projected.modeling_history_omitted {
        decoded.body.omit(Product::ModelingHistory);
    }
    if projected.states_omitted {
        decoded
            .body
            .omit(cadmpeg_core::decode::Product::StoredStates);
    }
    crate::geometry_admission::record_projected(
        &mut decoded.body.coverage,
        projected.line_endpoints,
    );
    refresh_parameter_unit_loss(ctx, token, &decoded.ir, &mut decoded.body.losses)?;
    if ctx.wants(Product::ModelingHistory) {
        report_unstated_embosses(&decoded.ir, &mut decoded.body.losses);
    }
    decoded.source_fidelity.attach_native_unknown_records(
        &mut decoded.ir,
        "f3d",
        projected.carried,
        ctx,
    )?;
    crate::design_v11::exactness::annotate(
        &decoded.ir,
        &mut decoded.source_fidelity.annotations,
        projected.marks,
        &projected.chosen_names,
    )?;
    if let Some((scope, gap)) = &projected.pose_gap {
        crate::design_v11::state_poses::state(
            ctx,
            &mut decoded.ir,
            &decoded.records,
            (scope, gap),
            &mut decoded.body.losses,
        );
    }
    release_projection_inputs(
        ctx,
        token,
        &mut decoded.ir,
        &mut decoded.source_fidelity.annotations,
    );
    decoded.ir.finalize();
    Ok(decoded)
}

pub(crate) fn decode_archive_member<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &'a ContainerScan<'a>,
    dialects: &cadmpeg_core::dialect::DialectLayers,
    member: &str,
    design: bool,
    native_compact: NativeCompact,
) -> Result<AuthoredDecoded, CodecError> {
    let mut decoded = decode_scanned_document(
        ctx,
        token,
        scan,
        crate::report::ReportScope::ArchiveMember {
            layers: dialects.clone(),
            member: member.to_owned(),
            design,
        },
        std::collections::BTreeMap::new(),
        native_compact,
    )?;
    let tail_nodes = std::mem::take(&mut decoded.tail_nodes);
    decoded.records.compact_histories(
        tail_nodes.as_deref().unwrap_or(&[]),
        Some(&decoded.scope_histories),
    );
    decoded.tail_nodes = tail_nodes;
    decoded.retain_image_with_ctx(ctx, scan.source_image, scan.source_image_arc.as_ref())?;
    decoded.operation_poses = crate::xref_compose::operation_pose::collect(
        ctx,
        token,
        scan,
        &decoded.ir,
        &decoded.records.component_paths,
        &mut decoded.body.losses,
    )?;
    decoded.records.component_paths = Vec::new();
    decoded.scene_sources = crate::scene::sources(ctx, token, scan, &decoded.ir)?;
    Ok(decoded)
}

fn decode_scanned_document<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &'a ContainerScan<'a>,
    report_scope: crate::report::ReportScope,
    solved: std::collections::BTreeMap<String, container::SolvedBytes>,
    native_compact: NativeCompact,
) -> Result<AuthoredDecoded, CodecError> {
    let mut admitted_entities = 0_u64;
    ctx.charge_entities(
        u64_from_index(scan.entries.len()),
        "admit F3D archive entries",
    )?;

    if ctx.container_only() {
        let mut untyped = std::collections::BTreeSet::new();
        if container::design_breps(scan).next().is_some()
            || container::text_brep_names(scan).next().is_some()
        {
            untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
        }
        if source_has_design_records(scan) {
            untyped.insert(cadmpeg_core::decode::ArenaClass::Design);
        }
        let MetadataIr {
            ir,
            mut source_attributes,
            unknowns,
        } = build_metadata_ir(scan)?;
        let mut given_up = Vec::new();
        annotate_docstruct(ctx, &mut source_attributes, &mut given_up, scan)?;
        let annotations = populate_annotations(
            &ir,
            &crate::design::sketches::Sketches::default(),
            scan,
            &F3dNative::default(),
            None,
            &unknowns,
        )?;
        let mut report = crate::report::build_decode_report(
            scan,
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
            vec![material_untransferred()],
        )?;
        let mut unread = Vec::new();
        let table = match crate::xref::decode(ctx, scan, &mut unread) {
            Ok(table) => table,
            Err(crate::xref::XrefFailure { error, .. }) if crate::xref::refuses(&error) => {
                return Err(error);
            }
            Err(failure) => {
                given_up.extend(failure.give_up(ctx, scan)?);
                None
            }
        };
        let kind = classify_references(ctx, &mut report, scan, table.as_ref(), false)?;
        charge_untransferred_brep(
            &mut report,
            untransferred_brep(scan, &ModelBrepOutcome::NotAttempted),
            kind,
        );
        for failure in &unread {
            given_up.extend(failure.give_up(ctx, scan)?);
        }
        return decode_result(
            ctx,
            scan,
            report_scope,
            ir,
            report,
            RetainedArtifacts {
                token,
                given_up,
                annotations,
                unknowns,
                untyped,
                source_attributes,
                scope_histories: ScopeHistories::default(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                superseded_poses: std::collections::BTreeSet::new(),
                insertion_frames: InsertionFrames::default(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                records: crate::design_v11::records::Records::default(),
                native_compact,
                decode_digest: None,
            },
            &mut admitted_entities,
        );
    }

    let (model_selection, unbound_body_bindings, all_body_visibility) =
        if cadmpeg_core::parallelism() > 1 {
            let (fused, vis) = cadmpeg_f3d_native::scoped::scope(|scope| {
                let vis =
                    scope.spawn(|| crate::design::decode::body::decode_all_body_visibility(scan));
                let fused =
                    crate::design::decode::body::design_model_selection_and_bindings(ctx, scan);
                (
                    fused,
                    vis.join()
                        .unwrap_or_else(|_| Err(CodecError::malformed("body visibility failed"))),
                )
            });
            let (sel, bind) = fused?;
            (sel, bind, Some(vis?))
        } else {
            let (sel, bind) =
                crate::design::decode::body::design_model_selection_and_bindings(ctx, scan)?;
            (sel, bind, None)
        };
    let model_breps = model_brep_candidates(scan, &model_selection.blob_names);
    let only_history_bodies = !unbound_body_bindings.is_empty()
        && unbound_body_bindings
            .iter()
            .all(|binding| binding.history_only);
    let mut brep_outcome = if model_selection.explicitly_empty {
        ModelBrepOutcome::ExplicitlyEmpty
    } else {
        ModelBrepOutcome::NotAttempted
    };

    let mut brep_given_up = Vec::new();
    if !model_breps.is_empty() {
        let mut primary_model_brep = None;
        let mut primary_kernel: Option<KernelFraming> = None;
        let qualify_ids = model_selection.blob_names.len() > 1;
        let mut brep = Brep::default();
        let mut past_tags = Vec::new();
        let mut body_visibilities = Vec::new();
        let mut decoded_brep_count = 0usize;
        let mut undecoded_candidates = NamedRecords::default();
        let all_body_visibility = match all_body_visibility {
            Some(vis) => vis,
            None => crate::design::decode::body::decode_all_body_visibility(scan)?,
        };
        let mut selected_body_keys =
            std::collections::HashMap::<String, std::collections::HashSet<u64>>::new();
        let mut map_selectors =
            std::collections::HashMap::<String, std::collections::BTreeSet<u64>>::new();
        for binding in &unbound_body_bindings {
            map_selectors
                .entry(binding.blob_name().to_owned())
                .or_default()
                .insert(binding.asm_body_key);
            if binding.history_only {
                selected_body_keys
                    .entry(binding.blob_name().to_owned())
                    .or_default();
                continue;
            }
            index_selected_body_key(
                &mut selected_body_keys,
                binding.blob_name(),
                binding.asm_body_key,
            );
        }
        let mut selected = SelectedBreps {
            solved,
            prereq_mode: prereq_mode(ctx, scan, &report_scope),
            selected_body_keys,
            map_selectors,
            all_body_visibility,
            qualify_ids,
            only_history_bodies,
        };
        let pending = selected.decode_waves(
            ctx,
            scan,
            &model_breps,
            cadmpeg_core::parallelism(),
            &mut |wave_breps, streams| {
                let mut total_capacities =
                    (wave_breps.len() > 1).then(|| total_brep_capacities(&streams));
                if decoded_brep_count > 1 {
                    if let Some(totals) = total_capacities.take() {
                        reserve_brep_capacities(&mut brep, &totals, |total, _| Some(total));
                    }
                }
                for (&candidate, stream) in wave_breps.iter().zip(streams) {
                    let stream = stream?;
                    brep_given_up.extend(stream.given_up);
                    past_tags.extend(stream.past_tags);
                    let past = !matches!(stream.outcome, ModelBrepOutcome::Failed { .. })
                        && names_past_bodies_only(&unbound_body_bindings, &candidate.name);
                    if matches!(stream.outcome, ModelBrepOutcome::Failed { .. })
                        || !matches!(brep_outcome, ModelBrepOutcome::Failed { .. })
                    {
                        brep_outcome = stream.outcome;
                    }
                    if let Some(part) = stream.part {
                        if decoded_brep_count == 1 {
                            if let Some(totals) = total_capacities.take() {
                                reserve_brep_capacities(&mut brep, &totals, usize::checked_sub);
                            }
                        }
                        if primary_model_brep.is_none() {
                            primary_model_brep = Some(candidate);
                            primary_kernel = stream.resolved_kernel;
                        }
                        body_visibilities.extend(stream.visibilities);
                        brep.append(part);
                        decoded_brep_count =
                            decoded_brep_count.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("F3D decoded BREP stream count overflow")
                            })?;
                    } else if !past {
                        undecoded_candidates.push(&candidate.name);
                    }
                }
                Ok(())
            },
        )?;
        drop(selected);
        brep.add_past_tags(past_tags);
        if let Some(primary_model_brep) = primary_model_brep {
            let resolved_primary = primary_kernel.map(|kernel| {
                let mut facts = primary_model_brep.clone();
                facts.kernel = Some(kernel);
                facts
            });
            let primary_ref = resolved_primary.as_ref().unwrap_or(primary_model_brep);
            let (session, path) = F3dDecodeSession::from_geometry(
                ctx,
                scan,
                primary_ref,
                brep,
                body_visibilities,
                &undecoded_candidates,
                DecodeSessionState {
                    token,
                    admitted_entities,
                    report_scope,
                    model_body_count: model_selection.body_count,
                    model_selection_losses: model_selection.losses,
                    given_up: brep_given_up,
                    native_compact,
                },
            )?;
            return session.into_result(path, pending);
        }
    }

    if let Some((text_facts, text_brep, undecoded)) =
        try_decode_text_model(ctx, scan, &mut brep_given_up)?
    {
        let (session, path) = F3dDecodeSession::from_geometry(
            ctx,
            scan,
            &text_facts,
            text_brep,
            Vec::new(),
            &undecoded,
            DecodeSessionState {
                token,
                admitted_entities,
                report_scope,
                model_body_count: model_selection.body_count,
                model_selection_losses: model_selection.losses,
                given_up: brep_given_up,
                native_compact,
            },
        )?;
        return session.into_result(path, None);
    }

    let (session, path) = F3dDecodeSession::from_metadata(
        ctx,
        scan,
        DecodeSessionState {
            token,
            admitted_entities,
            report_scope,
            model_body_count: model_selection.body_count,
            model_selection_losses: model_selection.losses,
            given_up: brep_given_up,
            native_compact,
        },
        &brep_outcome,
    )?;
    session.into_result(path, None)
}

struct MeshProjection {
    count: usize,
    unjoined: usize,
}

fn extend_unique_assets(
    prior: &[cadmpeg_ir::assets::Asset],
    assets: &mut Vec<cadmpeg_ir::assets::Asset>,
    incoming: Vec<cadmpeg_ir::assets::Asset>,
) -> Result<(), CodecError> {
    for asset in incoming {
        match prior
            .iter()
            .chain(assets.iter())
            .find(|existing| existing.id == asset.id)
        {
            Some(existing) if existing != &asset => {
                return Err(CodecError::malformed(format_args!(
                    "F3D embedded asset {} has conflicting projections",
                    asset.id.as_str()
                )));
            }
            Some(_) => {}
            None => assets.push(asset),
        }
    }
    Ok(())
}

fn collect_mesh_outcome(
    bodies: &mut Vec<crate::design::decode::mesh::MeshBody>,
    report: &mut DecodeBody,
    failed: &mut Vec<(String, CodecError)>,
    outcome: crate::design::decode::mesh::MeshContainerOutcome,
) -> Result<(), CodecError> {
    use crate::design::decode::mesh::MeshContainerOutcome;
    match outcome {
        MeshContainerOutcome::Joined(body) => {
            bodies.push(*body);
        }
        MeshContainerOutcome::Unjoined { entry_name } => push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshContainerUnjoined,
            format_args!(
                "mesh geometry container `{entry_name}` decoded but has no complete Design body join"
            ),
        ),
        MeshContainerOutcome::Failed {
            error, .. } if error.is_fatal() => return Err(error),
        MeshContainerOutcome::Failed { entry_name, error } => {
            failed.push((entry_name, error));
        }
        MeshContainerOutcome::Unplaced {
            error, .. } if error.is_fatal() => return Err(error),
        MeshContainerOutcome::Unplaced {
            entry_name,
            body_id,
            error,
        } => {
            report.losses.push(
                GivenUpRecord::new(
                    cadmpeg_ir::ids::Identity::new(&body_id)?,
                    Cause::Unreadable.of(&error),
                    format_args!(
                        "mesh body {body_id} from container `{entry_name}` was not placed: {error}"
                    ),
                )
                .loss(),
            );
        }
        MeshContainerOutcome::Missing { entry_name } => push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshContainerMissing,
            format_args!(
                "Design mesh body names `{entry_name}`, but no unique geometry container joined it"
            ),
        ),
    }
    Ok(())
}

fn external_image(
    id: cadmpeg_ir::assets::AssetId,
    filename: &str,
) -> Result<cadmpeg_ir::assets::Asset, CodecError> {
    cadmpeg_ir::assets::Asset::try_new(
        id,
        Some(filename.to_owned()),
        cadmpeg_ir::assets::image_media_type(filename).map(str::to_owned),
        cadmpeg_ir::assets::AssetContent::External {
            uri: cadmpeg_core::text::NonBlankString::new(filename)
                .ok_or_else(|| CodecError::malformed("a mesh texture file has a blank name"))?,
        },
        None,
    )
    .map_err(CodecError::Malformed)
}

fn insert_mesh_texture_table(
    tables: &mut std::collections::HashMap<String, Vec<(String, cadmpeg_ir::assets::AssetId)>>,
    tessellation_id: &str,
    table: &[(String, cadmpeg_ir::assets::AssetId)],
) -> Result<(), CodecError> {
    if tables.contains_key(tessellation_id) {
        return Err(CodecError::Malformed(
            "F3D mesh tessellation belongs to more than one texture table".into(),
        ));
    }

    let key = tessellation_id.to_owned();
    tables.insert(key, table.to_vec());
    Ok(())
}

fn project_inline_meshes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    native: &mut F3dNative,
    report: &mut DecodeBody,
) -> Result<usize, CodecError> {
    let mut unread = NamedRecords::default();
    let decoded = crate::design::decode::inline_mesh::decode_inline_meshes(ctx, scan, &mut unread);
    report.losses.extend(F3dLossCode::MeshInlineUndecoded.note_records_if_any(
            &unread,
            "record(s) of a mesh in a Design stream have a type version or layout that the decoder does not read; the mesh stays native.",
        ));
    let meshes = match decoded {
        Ok(meshes) => meshes,
        Err(error) if error.is_fatal() => return Err(error),
        Err(e) => {
            push_loss_vec(
                &mut report.losses,
                F3dLossCode::MeshInlineUndecoded,
                format_args!("the meshes of the Design streams could not be decoded: {e}"),
            );
            return Ok(0);
        }
    };
    let count = meshes.len();
    for (record, geometry) in meshes {
        let mesh = cadmpeg_ir::tessellation::TessellationMesh::from_corner_lanes(
            geometry.vertices,
            geometry.triangles,
            None,
        )
        .map_err(|error| {
            CodecError::malformed(format_args!("inline mesh record {}: {error}", record.id))
        })?;
        let tessellation = cadmpeg_ir::tessellation::Tessellation::from_parts(
            cadmpeg_ir::ids::TessellationId::mint(record.tessellation_id.clone())
                .map_err(|error| CodecError::Malformed(error.to_string()))?,
            mesh,
            Vec::new(),
        )
        .map_err(|error| CodecError::Malformed(error.to_string()))?
        .with_of(cadmpeg_ir::tessellation::Meshed::definition(
            crate::tree::file_root_id(),
        ));
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshInlineFrameAssumed,
            format_args!(
                "mesh {}: its vertices are read in the frame of the design",
                record.id
            ),
        );
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshInlineCurrentAssumed,
            format_args!(
                "mesh {}: it is stated as a mesh of the current model; the decoder does not read whether its scope is suppressed or rolled back, or whether a later item changes or removes it (DR-4169)",
                record.id
            ),
        );
        ir.model.tessellations.push(tessellation);
        native.design_inline_meshes.push(record);
    }
    Ok(count)
}

fn project_mesh_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    native: &mut F3dNative,
    report: &mut DecodeBody,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<MeshProjection, CodecError> {
    let inline = project_inline_meshes(ctx, scan, ir, native, report)?;
    let decoded = match crate::design::decode::mesh::decode_mesh_bodies(ctx, scan) {
        Ok(decoded) => decoded,
        Err(error) if error.is_fatal() => return Err(error),
        Err(e) => {
            let before = given_up.len();
            let cause = Cause::Undecoded.of(&e);
            for entry in crate::container::paramesh_entries(scan) {
                given_up.extend(scan.give_up_entry(
                    ctx,
                    &entry.name,
                    cause,
                    cause.error(format!("F3D mesh bodies could not be decoded: {e}")),
                )?);
            }
            if given_up.len() == before {
                push_loss_vec(
                    &mut report.losses,
                    F3dLossCode::MeshContainerUndecoded,
                    format_args!("mesh bodies could not be decoded: {e}"),
                );
            }
            return Ok(MeshProjection {
                count: inline,
                unjoined: 0,
            });
        }
    };
    crate::report::record_body_inventory(report, decoded.body_count, None);
    native.design_mesh_features = decoded.features;
    report.losses.extend(decoded.losses);
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_feature_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_face_group_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_word_losses(
            &native.design_mesh_features,
        ));
    let mut texture_assets = Vec::new();
    for texture in native
        .design_mesh_features
        .iter()
        .flat_map(|feature| &feature.texture_table)
        .flat_map(cadmpeg_f3d_native::records::mesh::DesignMeshTextureTable::resources)
    {
        if ir
            .model
            .assets
            .iter()
            .chain(&texture_assets)
            .any(|asset: &cadmpeg_ir::assets::Asset| asset.id == texture.asset)
        {
            continue;
        }
        let filename = texture.file.filename();
        let embedded = match texture.file.archive_entry_name() {
            Some(_) => crate::design::decode::image::embedded_image_asset(ctx, scan, filename)?,
            None => None,
        };
        texture_assets.push(match embedded {
            Some(asset) => asset,
            None => external_image(texture.asset.clone(), filename)?,
        });
    }
    extend_unique_assets(&[], &mut ir.model.assets, texture_assets)?;
    let mut texture_tables = std::collections::HashMap::new();
    for feature in &native.design_mesh_features {
        let mut texture_table = Vec::new();
        for texture in feature
            .texture_table
            .iter()
            .flat_map(|table| table.resources_in_flags_order())
        {
            let source_id = texture.resource_guid.as_str().to_owned();
            let asset = texture.asset.clone();
            texture_table.push((source_id, asset));
        }
        for body in feature.all_bodies() {
            if let Some(tessellation_id) = &body.tessellation_id {
                insert_mesh_texture_table(&mut texture_tables, tessellation_id, &texture_table)?;
            }
        }
    }
    let mut bodies = Vec::new();
    let unjoined = decoded
        .outcomes
        .iter()
        .filter(|outcome| {
            matches!(
                outcome,
                crate::design::decode::mesh::MeshContainerOutcome::Unjoined { .. }
            )
        })
        .count();
    let mut failed = Vec::new();
    for outcome in decoded.outcomes {
        collect_mesh_outcome(&mut bodies, report, &mut failed, outcome)?;
    }
    for (entry_name, error) in failed {
        let cause = Cause::Unreadable.of(&error);
        given_up.extend(scan.give_up_entry(ctx, &entry_name, cause, error)?);
    }
    let mut unresolved = std::collections::BTreeMap::<_, usize>::new();
    let projection = MeshProjection {
        count: bodies
            .len()
            .checked_add(inline)
            .ok_or_else(|| CodecError::malformed("F3D mesh body count overflow"))?,
        unjoined: if decoded.joined { unjoined } else { 0 },
    };
    for body in bodies {
        let texture_table = texture_tables
            .remove(body.tessellation.id.as_str())
            .ok_or_else(|| {
                CodecError::Malformed("F3D joined mesh body has no owning texture table".into())
            })?;
        let (texture_assignments, unresolved_textures) = mesh_texture_assignments(
            ctx,
            body.texture_ids.as_deref(),
            &texture_table,
            body.tessellation.triangle_count(),
        )?;
        if unresolved_textures > 0 {
            let mesh = body.tessellation.id.as_str();
            let triangles = body.tessellation.triangle_count();
            let numbers = body.texture_ids.as_ref().map_or(0, Vec::len);
            report.losses.push(F3dLossCode::MeshTextureUnresolved.note(if numbers == triangles {
                format!("{unresolved_textures} triangle(s) of mesh body {mesh} name no texture of the Design texture table; they stay untextured.")
            } else {
                format!("mesh body {mesh} states {numbers} texture number(s) for {triangles} triangle(s); the mesh stays untextured.")
            }));
        }
        for (domain, count) in body.unresolved_attributes {
            let entry = unresolved.entry(domain).or_default();
            *entry = entry.checked_add(count).ok_or_else(|| {
                CodecError::malformed("F3D unresolved mesh attribute count overflow")
            })?;
        }
        let tessellation = body
            .tessellation
            .with_texture_assignments(texture_assignments)
            .map_err(CodecError::malformed)?
            .with_of(cadmpeg_ir::tessellation::Meshed::definition(
                crate::tree::file_root_id(),
            ));
        ir.model.tessellations.push(tessellation);
    }
    if !texture_tables.is_empty() {
        return Err(CodecError::Malformed(
            "F3D mesh texture table has no joined tessellation body".into(),
        ));
    }
    report_unresolved_mesh_attributes(report, &unresolved);
    Ok(projection)
}

/// The texture assignments of a mesh, and the triangles whose texture number
/// names no texture. A number list of another length than the triangle list
/// assigns no texture.
fn mesh_texture_assignments(
    ctx: &DecodeContext<'_>,
    texture_ids: Option<&[u32]>,
    textures: &[(String, cadmpeg_ir::assets::AssetId)],
    triangle_count: usize,
) -> Result<
    (
        Vec<cadmpeg_ir::tessellation::TessellationTextureAssignment>,
        usize,
    ),
    CodecError,
> {
    let Some(texture_ids) = texture_ids else {
        return Ok((Vec::new(), 0));
    };
    if texture_ids.len() != triangle_count {
        return Ok((Vec::new(), triangle_count));
    }
    let mut unresolved = 0_usize;
    let mut triangles =
        ctx.alloc_filled(textures.len(), Vec::new(), "f3d mesh texture assignments")?;
    for (triangle, texture_id) in texture_ids.iter().enumerate() {
        if *texture_id == 0 {
            continue;
        }
        let assigned = texture_id
            .checked_sub(1)
            .and_then(|id| usize::try_from(id).ok())
            .and_then(|index| triangles.get_mut(index));
        let Some(assigned) = assigned else {
            unresolved = unresolved.checked_add(1).ok_or_else(|| {
                CodecError::malformed("F3D unresolved mesh texture count overflow")
            })?;
            continue;
        };
        assigned.push(u32::try_from(triangle).map_err(|_| {
            CodecError::Malformed("F3D mesh triangle ordinal is out of range".into())
        })?);
    }
    let mut assignments = Vec::new();
    for ((source_id, texture), triangles) in textures.iter().zip(triangles) {
        if triangles.is_empty() {
            continue;
        }

        let source_id = source_id.to_owned();
        let texture = texture.clone();
        assignments.push(cadmpeg_ir::tessellation::TessellationTextureAssignment {
            source_id: Some(source_id),
            triangles,
            ..cadmpeg_ir::tessellation::TessellationTextureAssignment::new(texture)
        });
    }
    Ok((assignments, unresolved))
}

fn report_unresolved_mesh_attributes(
    report: &mut DecodeBody,
    unresolved: &std::collections::BTreeMap<crate::paramesh::MeshAttributeDomain, usize>,
) {
    use crate::paramesh::MeshAttributeDomain;

    for (domain, count) in unresolved {
        let (addressing, reason) = match domain {
            MeshAttributeDomain::Corner => (
                "triangle corners",
                "their indexed value table or corner selector stream has no settled layout",
            ),
            MeshAttributeDomain::Triangle => (
                "triangles",
                "their element code or value count has no settled layout",
            ),
            MeshAttributeDomain::Vertex => (
                "vertices",
                "their element code does not settle a stored element layout of one value per \
                 vertex",
            ),
        };
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshAttributeNotTransferred,
            format_args!(
                "{count} mesh attribute channel(s) addressing {addressing} were not transferred: \
             {reason}."
            ),
        );
    }
}

fn annotate_docstruct(
    ctx: &DecodeContext<'_>,
    attributes: &mut std::collections::BTreeMap<String, String>,
    given_up: &mut Vec<GivenUpPart>,
    scan: &ContainerScan,
) -> Result<(), CodecError> {
    let error = match crate::xref::document_type(ctx, scan)? {
        DocumentType::NotStated => return Ok(()),
        DocumentType::Stated(docstruct) => {
            attributes.insert("docstruct_type".into(), docstruct.doc_type);
            match docstruct.subtype {
                None => return Ok(()),
                Some(serde_json::Value::String(subtype)) => {
                    attributes.insert("docstruct_subtype".into(), subtype);
                    return Ok(());
                }
                Some(_) => crate::xref::properties_error("docstruct.subtype is not a string"),
            }
        }
        DocumentType::Unreadable(error) => error,
    };
    given_up.extend(crate::xref::give_up_properties(ctx, scan, error)?);
    Ok(())
}

fn failed_target(
    table: &crate::xref::XrefTable,
    failure: &crate::xref::OccurrencePlacementFailure,
) -> String {
    table
        .references
        .iter()
        .find(|reference| {
            failure
                .link_names
                .iter()
                .any(|role| role == reference.neutron_role.as_str())
        })
        .map_or_else(
            || "an unresolved target".to_owned(),
            |reference| table.message_name(reference.relative_path.as_str()),
        )
}

fn report_xref_placement_failures(report: &mut DecodeBody, table: &crate::xref::XrefTable) {
    for (placement, carriers) in &table.ambiguous_current_poses {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefCurrentPoseAmbiguous,
            format_args!(
                "external occurrence placement {placement} is named by component-path carriers {carriers:?}, whose occurrence chains name no owner; none of them is selected"
            ),
        );
    }
    for placement in &table.unbound_legacy_placements {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefPlacementRoleUnbound,
            format_args!(
                "legacy external occurrence carrier {:?} has no container reference for roles {:?}",
                placement.carrier_record_index, placement.link_names
            ),
        );
    }
    let unbound_nested_poses = table
        .unbound_nested_poses
        .iter()
        .map(|(stream, carrier)| crate::xref_compose::own_path::carrier_name(stream, *carrier))
        .collect::<Vec<_>>();
    push_named(
        &mut report.losses,
        F3dLossCode::XrefContainedPoseNative,
        &unbound_nested_poses.iter().map(String::as_str).collect(),
        "component-path carrier(s) state the pose of an occurrence several placements inside an external occurrence that no placement of this document names; those poses stay native.",
    );
    for source in table
        .references
        .iter()
        .filter_map(|reference| reference.placement_source.as_ref())
    {
        for code in crate::xref::legacy_placement_path_assumptions(&source.frame_bytes) {
            let reading = if code == F3dLossCode::XrefPlacementOrdinalPrefixOneAssumed {
                "is read like one with the ordinal prefix 0 although it stores the prefix 1"
            } else {
                "uses the last path element's placement despite a leading null discriminator or target that differs"
            };
            report.losses.push(code.note(format!(
                "legacy placement carrier {} {reading}",
                source.carrier_record_index
            )));
        }
    }
    let native_metadata = table
        .references
        .iter()
        .filter(|reference| {
            reference
                .placement_source
                .as_ref()
                .is_some_and(crate::xref::legacy_placement_metadata_native)
        })
        .map(|reference| reference.id.as_str())
        .collect::<NamedRecords>();
    push_named(
        &mut report.losses,
        F3dLossCode::XrefPlacementMetadataNative,
        &native_metadata,
        "legacy external placement frame(s) retain their source occurrence identity, auxiliary metadata UUID, path discriminator, leading path elements, object prelude and ordinal in native source frames.",
    );
    if table.placement_metadata_missing && !table.references.is_empty() {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefPlacementMetadataMissing,
            format_args!(
                "external-reference placements were not inferred from Design streams without a paired MetaStream type table and record index"
            ),
        );
    }
    for failure in &table.placement_failures {
        if failure.pose_unstated {
            report
                .losses
                .push(crate::xref_compose::insertion_frame::unplaced_loss(
                    &failed_target(table, failure),
                    failure.carrier_record_index,
                    &failure.link_names,
                ));
            continue;
        }
        let target = failed_target(table, failure);
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefPlacementUndecoded,
            format_args!(
                "external occurrence {} has typed placement carrier {:?} for roles {:?} that did not close under its generation grammar",
                target, failure.carrier_record_index, failure.link_names
            ),
        );
    }
}

fn report_xref_placement_overrides(report: &mut DecodeBody, table: &crate::xref::XrefTable) {
    for override_ in &table.placement_overrides {
        let ordinal = override_.ordinal;
        let count = override_.count;
        let Some(reference) = table
            .references
            .iter()
            .find(|reference| reference.ordinal == ordinal)
        else {
            continue;
        };
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefPlacementSuperseded,
            format_args!(
                "{count} structured placement record(s) for external occurrence {} and role {} were superseded by scope-bound Component Insert carrier(s)",
                table.message_name(reference.relative_path.as_str()),
                reference.neutron_role
            ),
        );
    }
}

pub(crate) struct DesignCarriers {
    pub(crate) decoded_meshes: usize,
    pub(crate) unjoined_mesh_containers: usize,
    pub(crate) paramesh_entries: usize,
    pub(crate) brep_entries: usize,
    pub(crate) current_brep_streams: usize,
    pub(crate) selected_brep_streams: usize,
    pub(crate) model_body_maps_explicitly_empty: bool,
    pub(crate) text_brep_streams: usize,
    /// The bodies of the current model: the body-map pairs, and the
    /// bodies-root members where a model-body map can pair them. A member of
    /// a design whose maps are explicitly empty is the body of a rolled-back
    /// item (f3d.md §3.1, "Records of a rolled-back Extrude").
    pub(crate) declared_bodies: usize,
    pub(crate) sketch_entities: usize,
    pub(crate) reference_images: usize,
    pub(crate) rolled_back_scopes: usize,
    pub(crate) design_records: usize,
    pub(crate) design_decoded: bool,
    pub(crate) xref_unparsed: bool,
}

pub(crate) fn apply_carrier_classification(
    report: &mut DecodeBody,
    untransferred_brep: Vec<cadmpeg_ir::report::loss::LossNote>,
    carriers: &DesignCarriers,
    kind: DocumentKind,
) {
    let untransferred_mesh_containers = carriers
        .paramesh_entries
        .checked_sub(carriers.unjoined_mesh_containers)
        .filter(|containers| *containers > 0);
    if carriers.decoded_meshes > 0 {
        apply_mesh_body_classification(
            report,
            carriers.current_brep_streams,
            carriers.decoded_meshes,
        );
    } else if kind != DocumentKind::Assembly {
        if let (Some(untransferred_mesh_containers), 0) =
            (untransferred_mesh_containers, carriers.brep_entries)
        {
            push_loss_vec(
                &mut report.losses,
                F3dLossCode::MeshOnlyDesignUntransferred,
                format_args!(
                    "mesh-only design: the Design asset stores no BREP entry, and {untransferred_mesh_containers} of its mesh geometry container(s) transferred no mesh body"
                ),
            );
        } else {
            let empty = carriers.design_decoded
                && !carriers.xref_unparsed
                && carriers.model_body_maps_explicitly_empty
                && carriers.design_records == 0
                && carriers.sketch_entities == 0
                && carriers.reference_images == 0
                && untransferred_mesh_containers.is_none();
            if kind == DocumentKind::Model {
                apply_bodyless_design_classification(report, carriers, empty);
            }
            if !report.transfer.geometry_transferred() && carriers.design_records > 0 {
                push_loss_vec(
                    &mut report.losses,
                    F3dLossCode::DesignRecordsUntransferred,
                    format_args!(
                        "the Design stream holds {} carrier(s) that state geometry (features, sketches, components, or construction) and no geometry transferred",
                        carriers.design_records
                    ),
                );
            }
        }
    }
    charge_untransferred_brep(report, untransferred_brep, kind);
}

/// Charges the losses of the missing B-rep geometry, unless the document
/// needs none. A document type that does not read shows no such document.
fn charge_untransferred_brep(
    report: &mut DecodeBody,
    untransferred_brep: Vec<cadmpeg_ir::report::loss::LossNote>,
    kind: DocumentKind,
) {
    if kind != DocumentKind::Assembly && !report.transfer.geometry_transferred() {
        report.losses.splice(0..0, untransferred_brep);
    }
}

/// A document that needs no B-rep geometry has transferred its geometry.
fn settle_geometry_transferred(report: &mut DecodeBody) {
    report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(report.transfer.depth(), true);
}

fn apply_mesh_body_classification(
    report: &mut DecodeBody,
    current_brep_streams: usize,
    bodies: usize,
) {
    if current_brep_streams > 0 {
        return;
    }
    settle_geometry_transferred(report);
    push_loss_vec(
        &mut report.losses,
        F3dLossCode::MeshVertexPrecisionReduced,
        format_args!(
            "{bodies} mesh body geometry container(s) store vertex coordinates at f32 precision"
        ),
    );
}

fn apply_bodyless_design_classification(
    report: &mut DecodeBody,
    carriers: &DesignCarriers,
    empty_design: bool,
) {
    let &DesignCarriers {
        selected_brep_streams: brep_streams,
        text_brep_streams,
        declared_bodies,
        sketch_entities,
        reference_images,
        rolled_back_scopes,
        ..
    } = carriers;
    if brep_streams != 0
        || text_brep_streams != 0
        || declared_bodies != 0
        || (!empty_design && sketch_entities == 0 && reference_images == 0)
    {
        return;
    }
    settle_geometry_transferred(report);
    if empty_design {
        report.losses.push(F3dLossCode::EmptyDesign.note(
            "empty design: the document selects no body and declares no body, sketch entity, reference image, or Design record",
        ));
        return;
    }
    let sketches = if rolled_back_scopes == 0 {
        format!("its {sketch_entities} sketch entity(s) are its complete geometry")
    } else {
        format!("its {sketch_entities} sketch entity(s) require no BREP geometry")
    };
    let message = match (sketch_entities, reference_images) {
        (0, _) => format!(
            "presentation-only design: the document declares no body, and its {reference_images} reference-image timeline object(s) require no BREP geometry"
        ),
        (_, 0) => format!("sketch-only design: the document declares no body, and {sketches}"),
        _ => format!(
            "bodyless design: the document declares no body; {sketches}, and its {reference_images} reference-image timeline object(s) require no BREP geometry"
        ),
    };
    let marker = if rolled_back_scopes == 0 {
        String::new()
    } else {
        format!(
            "; {rolled_back_scopes} parameter scope(s) store the rolled-back flag, and their results are outside the current model"
        )
    };

    report
        .losses
        .push(F3dLossCode::BodylessDesignCarrier.note(format!("{message}{marker}")));
}

/// Classifies the document and names the external references that define the
/// model of an assembly
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
fn classify_references(
    ctx: &DecodeContext<'_>,
    report: &mut DecodeBody,
    scan: &ContainerScan,
    table: Option<&crate::xref::XrefTable>,
    model_body_maps_empty: bool,
) -> Result<DocumentKind, CodecError> {
    let kind = crate::xref::document_kind(ctx, scan, table, model_body_maps_empty)?;
    let Some(table) = table.filter(|_| kind != DocumentKind::Model) else {
        return Ok(kind);
    };
    if kind == DocumentKind::AssumedAssembly {
        report.losses.push(F3dLossCode::DocumentTypeAssumed.note(
            "the stored document type does not read; the document has external references and no \
             BREP stream, so it is read as an assembly, and its missing geometry stays a loss",
        ));
    }
    push_loss_vec(
        &mut report.losses,
        F3dLossCode::AssemblyComponentsExternal,
        format_args!(
            "assembly document: geometry is defined by {} external reference(s); decode the \
         containing .f3z archive to resolve them",
            table.references.len()
        ),
    );
    for reference in &table.references {
        let property_note = XrefPropertyNote(reference);
        match crate::xref::design_for(table, reference) {
            Some(design) => report.notes.push(format!(
                "xref {}: {:?} -> {} (lineage {}, version {}, {})",
                reference.ordinal,
                design.display_name,
                table.message_name(design.target_file_name.as_str()),
                design.lineage_urn,
                design.version_urn,
                property_note
            )),
            None => report.notes.push(format!(
                "xref {}: -> {} ({})",
                reference.ordinal,
                table.message_name(reference.relative_path.as_str()),
                property_note
            )),
        }
    }
    Ok(kind)
}

struct XrefPropertyNote<'a>(&'a cadmpeg_f3d_native::records::xref::XrefReference);

impl std::fmt::Display for XrefPropertyNote<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "neutronRole {}", self.0.neutron_role)?;
        if !self.0.neutron_data.is_empty() && self.0.neutron_data != self.0.neutron_role.as_str() {
            write!(formatter, ", neutronData {}", self.0.neutron_data)?;
        }
        Ok(())
    }
}

pub(crate) struct AuthoredDecoded {
    untyped: std::collections::BTreeSet<ArenaClass>,
    pub(crate) scene_sources: crate::scene::Sources,
    pub(crate) operation_poses:
        std::collections::BTreeMap<String, crate::xref::operation_pose::OperationPose>,
    pub(crate) insertion_frames: InsertionFrames,
    pub(crate) ir: CadIr,
    pub(crate) source: cadmpeg_ir::SourceMeta,
    pub(crate) body: DecodeBody,
    pub(crate) source_fidelity: cadmpeg_ir::SourceFidelity,
    pub(crate) scope_histories: ScopeHistories,
    pub(crate) parameters: Vec<crate::design::parameters::Parameter>,
    pub(crate) history_owners:
        std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    pub(crate) superseded_poses: std::collections::BTreeSet<String>,
    pub(crate) sketches: crate::design::sketches::Sketches,
    pub(crate) tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    pub(crate) records: crate::design_v11::records::Records,
    pub(crate) joints: Vec<ScopeJoint>,
}

type SourceImage<'a> = (&'a [u8], Option<&'a std::sync::Arc<[u8]>>);

impl AuthoredDecoded {
    fn clear_projection_inputs(&mut self) {
        self.scope_histories = ScopeHistories::default();
        self.parameters = Vec::new();
        self.history_owners = std::collections::HashMap::new();
        self.sketches = crate::design::sketches::Sketches::default();
        self.tail_nodes = None;
        self.records = crate::design_v11::records::Records::default();
        self.joints = Vec::new();
    }

    fn finalize_and_retain_image(
        &mut self,
        ctx: &DecodeContext<'_>,
        image: Option<SourceImage<'_>>,
    ) -> Result<(), CodecError> {
        let Some((bytes, member_arc)) = image else {
            self.ir.finalize();
            return Ok(());
        };
        if cadmpeg_core::parallelism() <= 1 {
            self.retain_image_with_ctx(ctx, bytes, member_arc)?;
            self.ir.finalize();
            return Ok(());
        }
        let pre_shared = member_arc
            .filter(|arc| std::ptr::eq(bytes.as_ptr(), arc.as_ptr()) && bytes.len() == arc.len())
            .or_else(|| {
                ctx.source_image().filter(|arc| {
                    std::ptr::eq(bytes.as_ptr(), arc.as_ptr()) && bytes.len() == arc.len()
                })
            })
            .map(std::sync::Arc::clone);
        let ir = &mut self.ir;
        let source_fidelity = &mut self.source_fidelity;
        let untyped = &mut self.untyped;
        let ((), retain_res) = cadmpeg_f3d_native::scoped::join(
            true,
            || ir.finalize(),
            || {
                let shared = pre_shared.unwrap_or_else(|| std::sync::Arc::from(bytes));
                let record = UnknownRecord::retained_arc(
                    cadmpeg_f3d_native::ids::file_source_image_id(),
                    0,
                    shared,
                    Vec::new(),
                );
                source_fidelity
                    .retain_unknown_records("f3d", [record])
                    .and_then(|()| {
                        source_fidelity.mark_untyped(
                            cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID,
                            std::mem::take(untyped),
                        )
                    })
            },
        );
        retain_res.map_err(Into::into)
    }

    fn retain_image_with_ctx(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        member_arc: Option<&std::sync::Arc<[u8]>>,
    ) -> Result<(), CodecError> {
        self.source_fidelity.retain_unknown_records(
            "f3d",
            [preserve_source_image_with_ctx(ctx, bytes, member_arc)],
        )?;
        self.source_fidelity.mark_untyped(
            cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID,
            std::mem::take(&mut self.untyped),
        )?;
        Ok(())
    }

    pub(crate) fn into_decoded(mut self) -> Decoded {
        self.ir.source = Some(self.source);
        Decoded {
            ir: self.ir,
            body: self.body,
            source_fidelity: self.source_fidelity,
        }
    }
}

struct RetainedArtifacts {
    token: NativeToken,
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    annotations: cadmpeg_ir::Annotations,
    unknowns: Vec<UnknownRecord>,
    untyped: std::collections::BTreeSet<cadmpeg_core::decode::ArenaClass>,
    source_attributes: std::collections::BTreeMap<String, String>,
    scope_histories: ScopeHistories,
    parameters: Vec<crate::design::parameters::Parameter>,
    history_owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    superseded_poses: std::collections::BTreeSet<String>,
    insertion_frames: InsertionFrames,
    sketches: crate::design::sketches::Sketches,
    tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    records: crate::design_v11::records::Records,
    joints: Vec<ScopeJoint>,
    native_compact: NativeCompact,
    decode_digest: Option<cadmpeg_ir::hash::digest::Sha256Digest>,
}

fn decode_result(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    report_scope: crate::report::ReportScope,
    mut ir: CadIr,
    mut report: DecodeBody,
    retained: RetainedArtifacts,
    admitted_entities: &mut u64,
) -> Result<AuthoredDecoded, CodecError> {
    let entity_count = u64_from_index(ir.entity_count())
        .checked_add(u64_from_index(retained.joints.len()))
        .ok_or_else(|| CodecError::malformed("F3D entity count overflow"))?;
    ctx.admit_entities(entity_count, admitted_entities, "admit F3D entities")?;
    if ctx.depth() == DecodeDepth::Design
        && !ctx.wants(Product::StoredStates)
        && source_has_history_records(scan)
    {
        report.omit(Product::StoredStates);
        if !ctx.wants(Product::ModelingHistory) {
            report.omit(Product::ModelingHistory);
        }
    }
    let token = retained.token;
    if retained.native_compact == NativeCompact::Off {
        cam::capture(ctx, token, scan, &mut ir)?;
    }
    report.losses.extend(saved_free_edge_bodies_loss(&ir));
    let decode_digest = if ctx.wants_native("f3d")
        || ctx.wants(Product::ModelingHistory)
        || ctx.wants(Product::StoredStates)
    {
        retained
            .decode_digest
            .unwrap_or_else(|| cadmpeg_ir::hash::digest::Sha256Digest::digest(scan.source_image))
    } else {
        cadmpeg_ir::hash::digest::Sha256Digest::from_bytes([0; 32])
    };
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(retained.annotations, decode_digest);
    source_fidelity.attach_native_unknown_records(&mut ir, "f3d", retained.unknowns, ctx)?;
    commit_parts(
        ctx,
        scan.given_up.iter().cloned(),
        &mut ir,
        &mut source_fidelity,
        &mut Vec::new(),
    )?;
    commit_parts(
        ctx,
        retained.given_up,
        &mut ir,
        &mut source_fidelity,
        &mut report.losses,
    )?;
    let archive_member = match &report_scope {
        crate::report::ReportScope::ArchiveMember { member, .. } => Some(member.as_str()),
        crate::report::ReportScope::Standalone => None,
    };
    if archive_member.is_some() {
        report
            .losses
            .extend(crate::tree::state_root_definition(ctx, token, &mut ir)?);
        crate::design::decode::units::state_document_units(scan, &mut ir, &mut report.losses);
    }
    crate::cam::project::collect(
        ctx,
        token,
        scan,
        archive_member,
        &mut ir,
        &mut report.losses,
    )?;
    let source = crate::report::classify_document(
        scan,
        report_scope,
        retained.source_attributes,
        &mut report,
    )?;
    ir.finalize();
    let mut joints = retained.joints;
    joints.sort_by(|left, right| left.id.cmp(&right.id));
    let mut records = retained.records;
    records.drop_named_beside_unread(container::possible_history_entries(scan));
    Ok(AuthoredDecoded {
        untyped: retained.untyped,
        scene_sources: crate::scene::Sources::new(),
        operation_poses: std::collections::BTreeMap::new(),
        ir,
        source,
        body: report,
        source_fidelity,
        scope_histories: retained.scope_histories,
        parameters: retained.parameters,
        history_owners: retained.history_owners,
        superseded_poses: retained.superseded_poses,
        insertion_frames: retained.insertion_frames,
        sketches: retained.sketches,
        tail_nodes: retained.tail_nodes,
        records,
        joints,
    })
}

pub(crate) fn commit_parts(
    ctx: &DecodeContext<'_>,
    parts: impl IntoIterator<Item = GivenUpPart>,
    ir: &mut CadIr,
    fidelity: &mut cadmpeg_ir::SourceFidelity,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let owner = file_definition(&ir.model).map(cadmpeg_ir::ids::Identity::from);
    let parts = parts.into_iter().map(|part| match &owner {
        Some(owner) if part.kind() == container::ENTRY_PART => part.contained_in(owner.clone()),
        _ => part,
    });
    GivenUpPart::commit_all(parts, ctx, ir, fidelity, losses)
}

fn file_definition(
    model: &cadmpeg_ir::document::Model,
) -> Option<cadmpeg_ir::ids::ProductDefinitionId> {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::Storage;
    use std::collections::BTreeSet;
    let held = model
        .product_definitions
        .iter()
        .filter(|definition| !matches!(definition.storage, Storage::External(_)))
        .map(|definition| &definition.id)
        .collect::<BTreeSet<_>>();
    let local = |occurrence: &'_ cadmpeg_ir::products::Occurrence| -> Option<&ProductDefinitionId> {
        held.get(&occurrence.prototype).copied()
    };
    let own = |definition: &&ProductDefinitionId| {
        !cadmpeg_f3d_native::ids::is_member_identity(definition.as_str())
    };
    let root_prototypes = |stored_frame: bool| {
        model
            .occurrences
            .iter()
            .filter(|occurrence| {
                crate::tree::is_top_level(&model.product_definitions, &occurrence.id)
            })
            .filter(move |occurrence| {
                crate::design::components::is_stored_frame_occurrence(occurrence) == stored_frame
            })
            .filter_map(local)
            .filter(own)
            .collect::<BTreeSet<_>>()
    };
    let mut top = root_prototypes(false);
    if top.is_empty() {
        top = root_prototypes(true);
    }
    if top.is_empty() {
        let placed = model
            .occurrences
            .iter()
            .filter_map(local)
            .collect::<std::collections::BTreeSet<_>>();
        top = model
            .product_definitions
            .iter()
            .filter(|definition| !definition.is_root())
            .map(|definition| &definition.id)
            .filter(|definition| held.contains(definition) && !placed.contains(definition))
            .filter(own)
            .collect();
    }
    let mut top = top.into_iter();
    match (top.next(), top.next()) {
        (Some(definition), None) => Some(definition.clone()),
        (None, _) => model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone()),
        _ => None,
    }
}

pub(crate) fn preserve_source_image_with_ctx(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    member_arc: Option<&std::sync::Arc<[u8]>>,
) -> UnknownRecord {
    let shared = member_arc
        .filter(|arc| std::ptr::eq(bytes.as_ptr(), arc.as_ptr()) && bytes.len() == arc.len())
        .or_else(|| {
            ctx.source_image().filter(|arc| {
                std::ptr::eq(bytes.as_ptr(), arc.as_ptr()) && bytes.len() == arc.len()
            })
        })
        .map_or_else(|| std::sync::Arc::from(bytes), std::sync::Arc::clone);
    UnknownRecord::retained_arc(
        cadmpeg_f3d_native::ids::file_source_image_id(),
        0,
        shared,
        Vec::new(),
    )
}

fn stream_name(entry_name: &str) -> cadmpeg_ir::StreamName {
    cadmpeg_ir::stream_name!("f3d:")
        .with_suffix(cadmpeg_f3d_native::ids::identity_key_component(entry_name))
}

fn note_source_annotation(
    annotations: &mut AnnotationBuilder,
    streams: &std::collections::HashMap<String, StreamHandle>,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    source_id: &str,
    tag: &str,
) {
    if let Some(stream) =
        cadmpeg_f3d_native::ids::native_stream(source_id).and_then(|scope| streams.get(scope))
    {
        annotations.note(key, stream, None, Some(tag));
    }
}

/// Rows of one source family below which a worker batch is not split.
const NOTE_FAMILY_CHUNK: usize = 4096;

/// Notes the source provenance of each row of one family as
/// [`note_source_annotation`] notes the rows in order: worker batches carry
/// each row's position, and the tables merge them once, the last note of a
/// key winning.
fn note_source_family<R: Sync>(
    annotations: &mut AnnotationBuilder,
    streams: &std::collections::HashMap<String, StreamHandle>,
    rows: &[R],
    tag: &str,
    id: impl Fn(&R) -> &str + Sync,
    min_chunk: usize,
) -> Result<(), CodecError> {
    let workers = cadmpeg_core::parallelism();
    let div_ceil = |n: usize, d: usize| -> Result<usize, CodecError> {
        if d == 0 {
            return Err(CodecError::malformed("F3D annotation divisor is zero"));
        }
        if n == 0 {
            return Ok(0);
        }
        n.checked_sub(1)
            .and_then(|v| v.checked_div(d))
            .and_then(|q| q.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3D annotation chunk calculation overflow"))
    };
    let chunk = div_ceil(rows.len(), workers)?.max(min_chunk).max(1);
    let batch_count = div_ceil(rows.len(), chunk)?;
    let batches = Schedule::at_once(workers).map(batch_count, |index| {
        let start = index
            .checked_mul(chunk)
            .ok_or_else(|| CodecError::malformed("F3D annotation batch start overflow"))?;
        let end = start
            .checked_add(chunk)
            .map_or(rows.len(), |next| rows.len().min(next));
        let rows = &rows[start..end];
        let mut batch = ProvenanceBatch::with_capacity(rows.len());
        for (offset, row) in rows.iter().enumerate() {
            let source_id = id(row);
            let key = cadmpeg_ir::ids::Identity::new(source_id).map_err(CodecError::malformed)?;
            if let Some(stream) = cadmpeg_f3d_native::ids::native_stream(source_id)
                .and_then(|scope| streams.get(scope))
            {
                let ordinal = start
                    .checked_add(offset)
                    .ok_or_else(|| CodecError::malformed("F3D annotation row ordinal overflow"))?;
                batch.note(u64_from_index(ordinal), key, stream, None, Some(tag));
            }
        }
        batch.sort();
        Ok::<_, CodecError>(batch)
    });
    let batches = batches.into_iter().collect::<Result<Vec<_>, _>>()?;
    annotations.note_batches(batches);
    Ok(())
}

fn mark_planar_z_noise_fields(
    annotations: &mut AnnotationBuilder,
    projected: &cadmpeg_ir::design::ids::SketchEntityId,
    planar_z_noise: Option<[f64; 3]>,
) -> Result<(), cadmpeg_core::CodecError> {
    if planar_z_noise.is_some() {
        for field in ["geometry.start", "geometry.end"] {
            annotations.derived(projected, field)?;
        }
    }
    Ok(())
}

fn derived_only_annotations(
    ir: &CadIr,
    sketches: &crate::design::sketches::Sketches,
    scan: &ContainerScan,
    native: &F3dNative,
    brep: Option<&[cadmpeg_asm::brep::annotations::AnnotationRecord]>,
) -> Result<cadmpeg_ir::Annotations, cadmpeg_core::CodecError> {
    let mut annotations = AnnotationBuilder::new();
    for record in brep.unwrap_or_default() {
        record.mark(&mut annotations)?;
    }
    if native
        .sketch_curve_identities
        .iter()
        .any(|entity| entity.planar_z_noise.is_some())
    {
        let mut entities_by_native = std::collections::HashMap::new();
        for entity in &sketches.entities {
            if let Some(native_ref) = entity.native_ref.as_deref() {
                entities_by_native.entry(native_ref).or_insert(entity.id());
            }
        }
        for entity in &native.sketch_curve_identities {
            if let Some(projected) = entities_by_native.get(entity.id.as_str()) {
                mark_planar_z_noise_fields(&mut annotations, projected, entity.planar_z_noise)?;
            }
        }
    }
    Ok(appearance_annotations(ir, scan, annotations)?.build())
}

fn populate_annotations(
    ir: &CadIr,
    sketches: &crate::design::sketches::Sketches,
    scan: &ContainerScan,
    native: &F3dNative,
    brep: Option<&[cadmpeg_asm::brep::annotations::AnnotationRecord]>,
    unknowns: &[UnknownRecord],
) -> Result<cadmpeg_ir::Annotations, cadmpeg_core::CodecError> {
    populate_annotations_filtered(
        ir,
        sketches,
        scan,
        native,
        brep,
        unknowns,
        NativeCompact::Off,
    )
}

fn populate_annotations_filtered(
    ir: &CadIr,
    sketches: &crate::design::sketches::Sketches,
    scan: &ContainerScan,
    native: &F3dNative,
    brep: Option<&[cadmpeg_asm::brep::annotations::AnnotationRecord]>,
    unknowns: &[UnknownRecord],
    compact: NativeCompact,
) -> Result<cadmpeg_ir::Annotations, cadmpeg_core::CodecError> {
    let mut annotations = AnnotationBuilder::new();
    if let Some(records) = brep {
        annotate(&mut annotations, records, stream_name)?;
    }
    finish_annotations(
        annotations,
        ir,
        sketches,
        scan,
        native,
        (brep.is_some(), unknowns, compact),
    )
}

fn finish_annotations(
    mut annotations: AnnotationBuilder,
    ir: &CadIr,
    sketches: &crate::design::sketches::Sketches,
    scan: &ContainerScan,
    native: &F3dNative,
    (has_brep, unknowns, compact): (bool, &[UnknownRecord], NativeCompact),
) -> Result<cadmpeg_ir::Annotations, cadmpeg_core::CodecError> {
    use std::collections::HashMap;

    let streams = scan
        .entries
        .iter()
        .map(|entry| {
            let name = stream_name(&entry.name);
            (name.as_str().to_owned(), StreamHandle::new(name))
        })
        .collect::<HashMap<_, _>>();

    let mut constraints_by_native = HashMap::new();
    for constraint in &sketches.constraints {
        if let Some(native_ref) = constraint.native_ref.as_deref() {
            if !constraints_by_native.contains_key(native_ref) {
                constraints_by_native.insert(native_ref, &constraint.id);
            }
        }
    }
    let mut entities_by_native = HashMap::new();
    for entity in &sketches.entities {
        if let Some(native_ref) = entity.native_ref.as_deref() {
            if !entities_by_native.contains_key(native_ref) {
                entities_by_native.insert(native_ref, entity.id());
            }
        }
    }
    let planar_sketches = sketches
        .planar
        .iter()
        .map(|sketch| sketch.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let spatial_sketches = sketches
        .spatial
        .iter()
        .map(|sketch| sketch.id.as_str())
        .collect::<std::collections::HashSet<_>>();

    macro_rules! note_family {
        ($family:expr, $tag:literal) => {
            note_source_family(
                &mut annotations,
                &streams,
                &$family,
                $tag,
                |entity| entity.id.as_str(),
                NOTE_FAMILY_CHUNK,
            )?
        };
    }
    macro_rules! note {
        ($id:expr, $tag:expr $(,)?) => {{
            note_source_annotation(
                &mut annotations,
                &streams,
                cadmpeg_ir::ids::Identity::new($id).map_err(CodecError::malformed)?,
                $id,
                $tag,
            );
        }};
    }
    macro_rules! note_shared {
        ($id:expr, $tag:expr $(,)?) => {{
            let id: &cadmpeg_f3d_native::history_records::SharedText = $id;
            note_source_annotation(
                &mut annotations,
                &streams,
                cadmpeg_ir::ids::Identity::from_shared(id.shared())
                    .map_err(CodecError::malformed)?,
                id,
                $tag,
            );
        }};
    }
    macro_rules! note_projected {
        ($id:expr, $source:expr, $tag:expr $(,)?) => {{
            note_source_annotation(&mut annotations, &streams, $id, $source, $tag);
        }};
    }
    {
        if compact.keep_arena("construction_recipes") {
            note_family!(native.construction_recipes, "construction_recipe");
        }
        if compact.keep_arena("persistent_references") {
            note_family!(native.persistent_references, "persistent_reference");
        }
        if compact.keep_arena("lost_edge_references") {
            for entity in &native.lost_edge_references {
                note!(&entity.id, "EDGE_REFERENCE_LOST");
            }
        }
        if compact.keep_arena("design_types") {
            for entity in &native.design_types {
                note!(entity.id(), "design_type");
            }
        }
        for entity in &native.design_parameters {
            note!(&entity.id, "design_parameter");
        }
        for entity in &native.design_parameter_companions {
            note!(entity.id(), "design_parameter_companion");
        }
        let defer_standalone = compact == NativeCompact::Standalone;
        for entity in &native.design_dimension_locus_pairs {
            if !defer_standalone {
                note!(&entity.id, "design_dimension_locus_pair");
            }
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_annotation_frames {
            if !defer_standalone {
                note!(&entity.id, "design_dimension_annotation_frame");
            }
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        let mut companions = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
        for companion in &native.design_parameter_companions {
            if let Some(projected) = constraints_by_native.get(companion.id()) {
                companions
                    .entry((
                        cadmpeg_f3d_native::ids::native_stream(companion.id()),
                        companion.record_index(),
                    ))
                    .or_insert(*projected);
            }
        }
        for entity in &native.design_dimension_presentation_frames {
            if !defer_standalone {
                note!(&entity.id, "design_dimension_presentation_frame");
            }
            let projected = companions.get(&(
                cadmpeg_f3d_native::ids::native_stream(&entity.id),
                entity.governing_companion_record_index,
            ));
            if let Some(projected) = projected {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_locus_groups {
            if !defer_standalone {
                note!(&entity.id, "design_dimension_locus_group");
            }
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_null_locus_pairs {
            if !defer_standalone {
                note!(&entity.id, "design_dimension_null_locus_pair");
            }
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        if compact.keep_arena("design_parameter_owners") {
            for entity in &native.design_parameter_owners {
                note!(entity.id(), "design_parameter_owner");
            }
        }
        for entity in &native.design_parameter_scopes {
            note!(&entity.id, "design_parameter_scope");
        }
        if compact.keep_arena("design_edge_operands") {
            for entity in &native.design_edge_operands {
                note!(&entity.id, "design_edge_operand");
            }
        }
        if compact.keep_arena("design_face_operands") {
            for entity in &native.design_face_operands {
                note!(&entity.id, "design_face_operand");
            }
        }
        if compact.keep_arena("design_face_source_groups") {
            for entity in &native.design_face_source_groups {
                note!(&entity.id, "design_face_source_group");
            }
        }
        for entity in &native.design_sketch_placements {
            if !defer_standalone {
                note!(&entity.id, "design_sketch_placement");
            }
            let planar = crate::record_ids::neutral_sketch_id(entity);
            if planar_sketches.contains(planar.as_str()) {
                note_projected!(&planar, &entity.id, "sketch");
            }
            let spatial = crate::record_ids::neutral_spatial_sketch_id(entity);
            if spatial_sketches.contains(spatial.as_str()) {
                note_projected!(&spatial, &entity.id, "spatial_sketch");
            }
        }
        if compact.keep_arena("design_entity_headers") {
            for entity in &native.design_entity_headers {
                note!(&entity.id, "design_entity_header");
            }
        }
        if compact.keep_arena("design_record_headers") {
            for entity in &native.design_record_headers {
                note!(&entity.id, "design_record_header");
            }
        }
        if compact.keep_arena("design_body_members") {
            for entity in &native.design_body_members {
                note!(entity.id(), "BodiesRoot");
            }
        }
        if compact.keep_arena("design_material_assignments") {
            for entity in &native.design_material_assignments {
                note!(&entity.id, "material_assignment");
            }
        }
        for entity in &native.sketch_relations {
            note!(&entity.id, "sketch_relation");
            if constraints_by_native.contains_key(entity.id.as_str()) {
                let constraint = cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                    &entity.id,
                    entity.record_index,
                );
                note_projected!(&constraint, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.sketch_points {
            note!(&entity.id, "sketch_point");
            if let Some(projected) = entities_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_entity");
            }
            if constraints_by_native.contains_key(entity.id.as_str()) {
                let constraint = cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                    &entity.id,
                    entity.record_index,
                );
                note_projected!(&constraint, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.sketch_curve_identities {
            note!(&entity.id, "sketch_curve");
            if let Some(projected) = entities_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_entity");
                mark_planar_z_noise_fields(&mut annotations, projected, entity.planar_z_noise)?;
            }
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        if compact.keep_arena("sketch_surfaces") {
            for entity in &native.sketch_surfaces {
                note!(&entity.id, "sketch_surface");
            }
        }
        if compact.keep_arena("sketch_geometry_groups") {
            for entity in &native.sketch_geometry_groups {
                note!(&entity.id, "sketch_geometry_group");
            }
        }
        if compact.keep_arena("sketch_derivations") {
            for entity in &native.sketch_derivations {
                note!(&entity.id, "sketch_derivation");
            }
        }
        if compact.keep_arena("sketch_curve_links") {
            note_family!(native.sketch_curve_links, "sketch_curve_link");
        }
        if compact.keep_arena("persistent_design_links") {
            for entity in &native.persistent_design_links {
                note!(&entity.id, "persistent_design_link");
            }
        }
        if compact.keep_arena("persistent_subentity_tags") {
            note_family!(native.persistent_subentity_tags, "persistent_subentity_tag");
        }
        if compact.keep_arena("act_entities") {
            for entity in &native.act_entities {
                note!(entity.id(), "ACTEntity");
            }
        }
        if compact.keep_arena("act_guids") {
            for entity in &native.act_guids {
                note!(entity.id(), "ACTGuid");
            }
        }
        if compact.keep_arena("act_registry_channels") {
            for entity in &native.act_registry_channels {
                note!(entity.id(), "ACTRegistryChannel");
            }
        }
        if compact.keep_arena("act_component_links") {
            for entity in &native.act_component_links {
                note!(entity.id(), "ACTComponentLink");
            }
        }
        if compact.keep_arena("act_table_references") {
            for entity in &native.act_table_references {
                note!(entity.id(), "ACTTableReference");
            }
        }
        let keep_boards = compact.keep_arena("asm_bulletin_boards");
        let keep_changes = compact.keep_arena("asm_entity_changes");
        let keep_history_records = compact.keep_arena("asm_history_records");
        for history in &native.asm_histories {
            note!(&history.id, "history_stream");
            for state in history.states() {
                note!(&state.id, "delta_state");
                if keep_boards || keep_changes {
                    for board in &state.bulletin_boards {
                        if keep_boards {
                            note_shared!(&board.id, "BulletinBoard");
                        }
                        if keep_changes {
                            for change in &board.changes {
                                note_shared!(&change.id, "entity_change");
                            }
                        }
                    }
                }
                if keep_history_records {
                    for record in &state.records {
                        note_shared!(&record.id, record.name());
                    }
                }
            }
        }
    }

    let mut annotations = appearance_annotations(ir, scan, annotations)?;
    if !has_brep {
        if let Some(fallback) = container::select_fallback_brep(scan) {
            let stream = StreamHandle::new(stream_name(&fallback.name));
            for unknown in unknowns {
                annotations.note(unknown.id(), &stream, unknown.offset(), Some("opaque_brep"));
            }
        }
    }
    Ok(annotations.build())
}

fn appearance_annotations(
    ir: &CadIr,
    scan: &ContainerScan<'_>,
    mut annotations: AnnotationBuilder,
) -> Result<AnnotationBuilder, CodecError> {
    let appearance_stream = scan
        .entries
        .iter()
        .find(|entry| scan.is_design_asset_entry(entry, ContainerRole::ProteinAssets))
        .map(|entry| StreamHandle::new(stream_name(&entry.name)));
    if let Some(stream) = appearance_stream {
        for appearance in &ir.model.appearances {
            annotations.note(
                &appearance.id,
                &stream,
                None,
                Some(appearance.schema.as_deref().unwrap_or("appearance")),
            );
            cadmpeg_protein::appearance::mark_mappings_inferred(&mut annotations, appearance)?;
        }
    }
    Ok(annotations)
}

const DELTA_STATES: &str = "asm_delta_states";

fn compact_root_source_backed_for_states(
    token: NativeToken,
    ir: &mut CadIr,
    annotations: Option<&mut cadmpeg_ir::annotations::Annotations>,
) {
    compact_root_source_backed_except(
        token,
        ir,
        &["asm_delta_states", "design_parameter_scopes"],
        annotations,
    );
}

pub(crate) fn compact_root_source_backed_except(
    token: NativeToken,
    ir: &mut CadIr,
    except: &[&str],
    annotations: Option<&mut cadmpeg_ir::annotations::Annotations>,
) {
    let linked = cadmpeg_ir::native_refs::targets(&ir.model, &ir.design, &ir.process);
    let mut dropped_ids: Vec<String> = Vec::new();
    let track_dropped = annotations.is_some();
    retain_native_arenas(token, &mut ir.native, |arena_name, records| {
        if !F3dNative::is_source_backed_arena(arena_name) || except.contains(&arena_name) {
            return true;
        }
        records.retain(|record| {
            let id = record.id();
            let is_root = cadmpeg_f3d_native::ids::is_root_identity(id);
            if is_root && !linked.contains(id) {
                if track_dropped {
                    dropped_ids.push(id.to_owned());
                }
                false
            } else {
                true
            }
        });
        !records.is_empty()
    });
    if let Some(annotations) = annotations {
        if !dropped_ids.is_empty() {
            let dropped: cadmpeg_f3d_native::history_records::fast_map::FastSet<&str> =
                dropped_ids.iter().map(String::as_str).collect();
            annotations.remove_records_batch(&dropped);
        }
    }
}

fn deferred_standalone_annotation_tag(arena: &str) -> Option<&'static str> {
    match arena {
        "design_dimension_locus_pairs" => Some("design_dimension_locus_pair"),
        "design_dimension_annotation_frames" => Some("design_dimension_annotation_frame"),
        "design_dimension_presentation_frames" => Some("design_dimension_presentation_frame"),
        "design_dimension_locus_groups" => Some("design_dimension_locus_group"),
        "design_dimension_null_locus_pairs" => Some("design_dimension_null_locus_pair"),
        "design_sketch_placements" => Some("design_sketch_placement"),
        _ => None,
    }
}

pub(crate) fn compact_source_backed_native(
    token: NativeToken,
    ir: &mut CadIr,
    source_fidelity: &mut cadmpeg_ir::SourceFidelity,
) {
    compact_source_backed_native_with_streams(token, ir, source_fidelity, None);
}

fn compact_source_backed_native_with_streams(
    token: NativeToken,
    ir: &mut CadIr,
    source_fidelity: &mut cadmpeg_ir::SourceFidelity,
    deferred_streams: Option<&std::collections::HashMap<String, StreamHandle>>,
) {
    let root_retained = source_fidelity
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .is_some();
    let member_prefixes: cadmpeg_f3d_native::history_records::fast_map::FastSet<String> =
        source_fidelity
            .retained_records()
            .keys()
            .filter_map(|id| {
                let rest = id.as_str().strip_prefix("f3d:")?;
                let key = rest.strip_suffix("@file:source-image#0")?;
                Some(key.to_owned())
            })
            .collect();
    if !root_retained && member_prefixes.is_empty() {
        return;
    }
    let is_retained = |record_id: &str| -> bool {
        match cadmpeg_f3d_native::ids::member_key(record_id) {
            Some(key) => member_prefixes.contains(key),
            None => root_retained,
        }
    };
    let linked = cadmpeg_ir::native_refs::targets(&ir.model, &ir.design, &ir.process);
    let mut dropped_ids: Vec<String> = Vec::new();
    let mut deferred_survivors: Vec<(String, &'static str)> = Vec::new();
    retain_native_arenas(token, &mut ir.native, |arena_name, records| {
        if !F3dNative::is_source_backed_arena(arena_name) {
            return true;
        }
        let standalone_only = F3dNative::is_standalone_only_source_backed(arena_name);
        let deferred_tag =
            deferred_streams.and_then(|_| deferred_standalone_annotation_tag(arena_name));
        records.retain(|record| {
            let id = record.id();
            let is_root = cadmpeg_f3d_native::ids::is_root_identity(id);
            let can_omit = if standalone_only {
                is_root && root_retained
            } else {
                is_retained(id)
            };
            if can_omit && !linked.contains(id) {
                if deferred_tag.is_none() {
                    dropped_ids.push(id.to_owned());
                }
                false
            } else {
                if let Some(tag) = deferred_tag {
                    deferred_survivors.push((id.to_owned(), tag));
                }
                true
            }
        });
        !records.is_empty()
    });
    if !dropped_ids.is_empty() {
        let dropped: cadmpeg_f3d_native::history_records::fast_map::FastSet<&str> =
            dropped_ids.iter().map(String::as_str).collect();
        source_fidelity.annotations.remove_records_batch(&dropped);
    }
    if let Some(streams) = deferred_streams {
        if !deferred_survivors.is_empty() {
            let mut builder =
                AnnotationBuilder::resume(std::mem::take(&mut source_fidelity.annotations));
            for (id, tag) in deferred_survivors {
                if let Ok(key) = cadmpeg_ir::ids::Identity::new(&id) {
                    note_source_annotation(&mut builder, streams, key, &id, tag);
                }
            }
            source_fidelity.annotations = builder.build();
        }
    }
}

pub(crate) fn compact_root_source_backed(token: NativeToken, ir: &mut CadIr, reference: &CadIr) {
    let linked =
        cadmpeg_ir::native_refs::targets(&reference.model, &reference.design, &reference.process);
    let supplied_arenas: cadmpeg_f3d_native::history_records::fast_map::FastSet<&str> = reference
        .native
        .own(token)
        .map(|namespace| {
            namespace
                .arenas()
                .keys()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                .collect()
        })
        .unwrap_or_default();
    retain_native_arenas(token, &mut ir.native, |arena_name, records| {
        if !F3dNative::is_source_backed_arena(arena_name) {
            return true;
        }
        if cadmpeg_f3d_native::native::HISTORY_CHILD_ARENAS.contains(&arena_name)
            && supplied_arenas.contains(arena_name)
        {
            return !records.is_empty();
        }
        if supplied_arenas.contains(arena_name) {
            records.retain(|record| {
                let id = record.id();
                let is_root = cadmpeg_f3d_native::ids::is_root_identity(id);
                !is_root || linked.contains(id)
            });
        } else {
            records.retain(|record| !cadmpeg_f3d_native::ids::is_root_identity(record.id()));
        }
        !records.is_empty()
    });
}

pub(crate) fn release_projection_inputs(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::annotations::Annotations,
) {
    if ctx.wants_native("f3d") {
        return;
    }
    let linked = cadmpeg_ir::native_refs::targets(&ir.model, &ir.design, &ir.process);
    let history = ctx.wants(Product::ModelingHistory);
    retain_native_arenas(token, &mut ir.native, |arena_name, records| {
        if arena_name == DELTA_STATES || (!history && arena_name != "unknowns") {
            records.retain(|record| {
                let id = record.id();
                if linked.contains(id) {
                    true
                } else {
                    annotations.remove_record(id);
                    false
                }
            });
        }
        !records.is_empty()
    });
}

fn source_has_design_records(scan: &ContainerScan<'_>) -> bool {
    scan.entries.iter().any(|entry| {
        scan.is_design_stream(entry, ContainerRole::Bulkstream)
            || scan.is_design_asset_entry(entry, ContainerRole::DesignConfig)
    }) || source_has_history_records(scan)
}

fn geometry_only(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    report_scope: &crate::report::ReportScope,
) -> bool {
    ctx.depth() == DecodeDepth::Geometry
        && !ctx.wants_native("f3d")
        && !matches!(
            report_scope,
            crate::report::ReportScope::ArchiveMember { design: true, .. }
        )
        && (container::design_breps(scan).next().is_some()
            || container::text_brep_names(scan).next().is_some())
}

fn prereq_mode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    report_scope: &crate::report::ReportScope,
) -> prereqs::PrereqMode {
    if geometry_only(ctx, scan, report_scope) {
        prereqs::PrereqMode::GeometryOnly
    } else if ctx.depth() == DecodeDepth::Design
        && !ctx.wants(Product::ModelingHistory)
        && !ctx.wants(Product::StoredStates)
        && !ctx.wants_native("f3d")
        && !matches!(
            report_scope,
            crate::report::ReportScope::ArchiveMember { design: true, .. }
        )
    {
        prereqs::PrereqMode::NonHistoryDesign
    } else {
        prereqs::PrereqMode::FullDesign
    }
}

pub(crate) fn source_has_history_records(scan: &ContainerScan<'_>) -> bool {
    if container::history_breps(scan).any(|brep| !brep.empty_history) {
        return true;
    }
    let mut lazy: Vec<&container::BrepFacts> = container::design_breps(scan)
        .filter(|brep| brep.lazy && brep.name.to_ascii_lowercase().ends_with(".smbh"))
        .collect();
    lazy.sort_unstable_by_key(|brep| brep.uncompressed_len);
    lazy.into_iter().any(|brep| {
        scan.with_entry_bytes(&brep.name, |bytes| {
            Ok(container::has_non_empty_history(bytes))
        })
        .unwrap_or(false)
    })
}

struct BesidePrereqs {
    prereqs: prereqs::ProductPrereqs,
    material_assets: materials::DecodedMaterialAssets,
    decode_digest: Option<cadmpeg_ir::hash::digest::Sha256Digest>,
}

enum PendingBeside {
    Direct(cadmpeg_core::decode::Forked<BesidePrereqs>),
    Trace(BesidePrereqs, cadmpeg_core::decode::DecodeTrace),
}

fn decode_beside<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    mode: prereqs::PrereqMode,
) -> Result<BesidePrereqs, CodecError> {
    let mut prereqs = prereqs::decode_with_mode(ctx, scan, mode)?;
    let material_assets = materials::decode_assets(ctx, scan)?;
    prereqs.design_material_assignments = material_assets.design_assignments();
    let decode_digest = (ctx.wants_native("f3d")
        || ctx.wants(Product::ModelingHistory)
        || ctx.wants(Product::StoredStates))
    .then(|| cadmpeg_ir::hash::digest::Sha256Digest::digest(scan.source_image));
    Ok(BesidePrereqs {
        prereqs,
        material_assets,
        decode_digest,
    })
}

struct BrepCapacities {
    bodies: usize,
    regions: usize,
    shells: usize,
    faces: usize,
    loops: usize,
    coedges: usize,
    edges: usize,
    vertices: usize,
    points: usize,
    surfaces: usize,
    curves: usize,
    pcurves: usize,
    procedural_surfaces: usize,
    procedural_curves: usize,
    edge_continuities: usize,
    edge_ownerships: usize,
    vertex_ownerships: usize,
    face_sidedness: usize,
    face_native_keys: usize,
    tolerant_coedge_parameters: usize,
    tolerant_edge_tails: usize,
    tolerant_vertex_tails: usize,
    mesh_surface_sentinels: usize,
    transform_hints: usize,
    body_native_keys: usize,
    wire_topologies: usize,
    attributes: usize,
    unknowns: usize,
    annotation_records: usize,
    unbounded_faces: usize,
    undecoded_procedural_curve_edges: usize,
    approximated_procedural_curve_edges: usize,
    sketch_curve_links: usize,
    persistent_design_links: usize,
    persistent_subentity_tags: usize,
    creation_timestamps: usize,
}

fn total_brep_capacities(streams: &[Result<ModelStream, CodecError>]) -> BrepCapacities {
    let mut caps = BrepCapacities {
        bodies: 0,
        regions: 0,
        shells: 0,
        faces: 0,
        loops: 0,
        coedges: 0,
        edges: 0,
        vertices: 0,
        points: 0,
        surfaces: 0,
        curves: 0,
        pcurves: 0,
        procedural_surfaces: 0,
        procedural_curves: 0,
        edge_continuities: 0,
        edge_ownerships: 0,
        vertex_ownerships: 0,
        face_sidedness: 0,
        face_native_keys: 0,
        tolerant_coedge_parameters: 0,
        tolerant_edge_tails: 0,
        tolerant_vertex_tails: 0,
        mesh_surface_sentinels: 0,
        transform_hints: 0,
        body_native_keys: 0,
        wire_topologies: 0,
        attributes: 0,
        unknowns: 0,
        annotation_records: 0,
        unbounded_faces: 0,
        undecoded_procedural_curve_edges: 0,
        approximated_procedural_curve_edges: 0,
        sketch_curve_links: 0,
        persistent_design_links: 0,
        persistent_subentity_tags: 0,
        creation_timestamps: 0,
    };
    macro_rules! add_asm {
        ($part:ident; $($field:ident),+ $(,)?) => {
            $(caps.$field += $part.asm.$field.len();)+
        };
    }
    macro_rules! add_brep {
        ($part:ident; $($field:ident),+ $(,)?) => {
            $(caps.$field += $part.$field.len();)+
        };
    }
    for stream in streams {
        let Ok(stream) = stream else {
            break;
        };
        let Some(part) = &stream.part else {
            continue;
        };
        add_asm!(
            part;
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
            attributes,
            unknowns,
            annotation_records,
            unbounded_faces,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges,
        );
        add_brep!(
            part;
            sketch_curve_links,
            persistent_design_links,
            persistent_subentity_tags,
            creation_timestamps,
        );
    }
    caps
}

fn reserve_brep_capacities(
    brep: &mut Brep,
    totals: &BrepCapacities,
    extra: impl Fn(usize, usize) -> Option<usize>,
) {
    macro_rules! reserve_asm {
        ($($field:ident),+ $(,)?) => {
            $(
                if let Some(count) = extra(totals.$field, brep.asm.$field.len()) {
                    if count > 0 {
                        brep.asm.$field.reserve(count);
                    }
                }
            )+
        };
    }
    macro_rules! reserve_brep {
        ($($field:ident),+ $(,)?) => {
            $(
                if let Some(count) = extra(totals.$field, brep.$field.len()) {
                    if count > 0 {
                        brep.$field.reserve(count);
                    }
                }
            )+
        };
    }
    reserve_asm!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        pcurves,
        procedural_surfaces,
        procedural_curves,
        edge_continuities,
        edge_ownerships,
        vertex_ownerships,
        face_sidedness,
        face_native_keys,
        tolerant_coedge_parameters,
        tolerant_edge_tails,
        tolerant_vertex_tails,
        mesh_surface_sentinels,
        transform_hints,
        body_native_keys,
        wire_topologies,
        attributes,
        unknowns,
        annotation_records,
        unbounded_faces,
        undecoded_procedural_curve_edges,
        approximated_procedural_curve_edges,
    );
    reserve_brep!(
        sketch_curve_links,
        persistent_design_links,
        persistent_subentity_tags,
        creation_timestamps,
    );
}

struct ModelStream {
    outcome: ModelBrepOutcome,
    past_tags: Vec<cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag>,
    given_up: Vec<GivenUpPart>,
    part: Option<Brep>,
    visibilities: Vec<cadmpeg_f3d_native::records::bodies::BodyVisibility>,
    resolved_kernel: Option<KernelFraming>,
}

#[cfg_attr(test, derive(Default))]
struct SelectedBreps {
    solved: std::collections::BTreeMap<String, container::SolvedBytes>,
    prereq_mode: prereqs::PrereqMode,
    selected_body_keys: std::collections::HashMap<String, std::collections::HashSet<u64>>,
    map_selectors: std::collections::HashMap<String, std::collections::BTreeSet<u64>>,
    all_body_visibility: std::collections::HashMap<
        (String, u64),
        crate::design::decode::body::DecodedBodyVisibility,
    >,
    qualify_ids: bool,
    only_history_bodies: bool,
}

impl SelectedBreps {
    fn decode_waves<'a>(
        &mut self,
        ctx: &'a DecodeContext<'a>,
        scan: &'a ContainerScan<'a>,
        breps: &'a [&'a BrepFacts],
        workers: usize,
        merge: &mut impl FnMut(
            &[&'a BrepFacts],
            Vec<Result<ModelStream, CodecError>>,
        ) -> Result<(), CodecError>,
    ) -> Result<Option<PendingBeside>, CodecError> {
        let wants_history = ctx.wants(Product::ModelingHistory)
            || ctx.wants(Product::StoredStates)
            || ctx.wants_native("f3d");
        let (wave_bytes, inflight_bytes): (u64, u64) = if wants_history {
            (128 << 20, 64 << 20)
        } else {
            (256 << 20, 128 << 20)
        };
        let waves: Vec<_> =
            cadmpeg_core::decode::wave_ranges(breps, usize::MAX, wave_bytes, |brep| {
                brep.uncompressed_len
            })
            .collect();
        let schedule = cadmpeg_core::decode::ForkOptions {
            workers,
            max_inflight_weight: Some(inflight_bytes),
        };
        let inner_workers_for = |wave: &[&BrepFacts]| {
            if workers <= 1 {
                return 1;
            }
            let threshold = u64_from_index(PARALLEL_BREP_BYTES);
            let large_in_wave = wave
                .iter()
                .filter(|brep| brep.uncompressed_len >= threshold)
                .count();
            match large_in_wave {
                0 => 1,
                1 => workers,
                2..=4 => workers.checked_div(large_in_wave).unwrap_or(1).max(1),
                _ => 1,
            }
        };
        if let [range] = waves.as_slice() {
            let wave = &breps[range.clone()];
            let item_workers = inner_workers_for(wave);
            let (forks, wave_pending) = ctx.fork_each_with_beside(
                schedule,
                wave,
                |candidate| candidate.uncompressed_len,
                |local, candidate| self.stream(local, scan, candidate, item_workers).ok(),
                Some(|local: &DecodeContext<'_>| decode_beside(local, scan, self.prereq_mode).ok()),
            );
            let (streams, all_committed) =
                self.commit_or_serial(ctx, scan, wave, forks, item_workers);
            merge(wave, streams)?;
            for candidate in wave {
                self.solved.remove(&candidate.name);
            }
            return Ok(if all_committed {
                wave_pending.map(PendingBeside::Direct)
            } else {
                None
            });
        }
        let prereq_mode = self.prereq_mode;
        let beside_origin = ctx.checkpoint();
        let spawn_beside = workers >= 2;
        let (all_committed, beside_out) = cadmpeg_f3d_native::scoped::scope(|scope| {
            let beside_handle = spawn_beside.then(|| {
                scope.spawn(|| {
                    let beside_arena = cadmpeg_core::decode::DecodeArena::new();
                    let local = beside_origin.resume(&beside_arena);
                    let value = decode_beside(&local, scan, prereq_mode).ok()?;
                    let trace = local.take_trace();
                    Some((value, trace))
                })
            });
            let mut all_committed = true;
            let mut wave_err = None;
            for range in waves {
                let wave = &breps[range];
                let item_workers = inner_workers_for(wave);
                let forks = ctx.fork_each_with(
                    schedule,
                    wave,
                    |candidate| candidate.uncompressed_len,
                    |local, candidate| self.stream(local, scan, candidate, item_workers).ok(),
                );
                let (streams, committed) =
                    self.commit_or_serial(ctx, scan, wave, forks, item_workers);
                if !committed {
                    all_committed = false;
                }
                if let Err(err) = merge(wave, streams) {
                    wave_err = Some(err);
                    break;
                }
                for candidate in wave {
                    self.solved.remove(&candidate.name);
                }
            }
            let beside_out = beside_handle.and_then(|handle| handle.join().ok().flatten());
            if let Some(err) = wave_err {
                return Err(err);
            }
            Ok((all_committed, beside_out))
        })?;
        Ok(if all_committed {
            beside_out.map(|(value, trace)| PendingBeside::Trace(value, trace))
        } else {
            None
        })
    }

    fn commit_or_serial(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        wave: &[&BrepFacts],
        forks: Vec<cadmpeg_core::decode::Forked<ModelStream>>,
        item_workers: usize,
    ) -> (Vec<Result<ModelStream, CodecError>>, bool) {
        let mut streams = ctx.commit_prefix(forks).map(Ok).collect::<Vec<_>>();
        let done = streams.len();
        for candidate in &wave[done..] {
            streams.push(self.stream(ctx, scan, candidate, item_workers));
        }
        (streams, done == wave.len())
    }

    fn stream(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        candidate: &BrepFacts,
        item_workers: usize,
    ) -> Result<ModelStream, CodecError> {
        let Self {
            selected_body_keys,
            map_selectors,
            all_body_visibility,
            qualify_ids,
            only_history_bodies,
            ..
        } = self;
        let direct_namespace = qualify_ids
            .then(|| crate::brep::brep_identity_namespace(&candidate.name))
            .flatten()
            .filter(|ns| cadmpeg_asm::ids::is_valid_brep_namespace(ns));
        let (decoded_part, resolved_kernel) =
            cadmpeg_asm::ids::with_brep_namespace(direct_namespace, || {
                try_decode_brep(
                    ctx,
                    scan,
                    candidate,
                    self.solved.get(&candidate.name),
                    item_workers,
                )
            })?;
        let mut part = match decoded_part {
            Ok(part) => part,
            Err(failure) => {
                let cause = failure.cause();
                let given_up = scan.give_up_entry(
                    ctx,
                    &candidate.name,
                    cause,
                    cause.error(failure.to_string()),
                )?;
                return Ok(ModelStream {
                    outcome: ModelBrepOutcome::Failed {
                        stream: candidate.name.clone(),
                    },
                    past_tags: Vec::new(),
                    given_up: given_up.into_iter().collect(),
                    part: None,
                    visibilities: Vec::new(),
                    resolved_kernel,
                });
            }
        };
        let blob_name = candidate.name.rsplit('/').next().unwrap_or(&candidate.name);
        for body in part.omit_sketch_region_bodies(
            ctx,
            selected_body_keys
                .get(blob_name)
                .map_or(0, std::collections::HashSet::len),
        )? {
            part.sketch_region_bodies_omitted
                .push(&format!("{blob_name}: {body}"));
        }
        let reads_ordinals = match (
            selected_body_keys.get(blob_name),
            map_selectors.get(blob_name),
        ) {
            (Some(live), Some(all)) => {
                crate::brep::body_map_reads_ordinals(&part.asm.body_native_keys, live, all)
            }
            _ => false,
        };
        if reads_ordinals {
            part.ordinal_blobs.insert(blob_name.to_owned());
        }
        for selector in map_selectors.get(blob_name).into_iter().flatten() {
            let consumed =
                (selected_body_keys.get(blob_name)).is_none_or(|live| !live.contains(selector));
            let keys = part.asm.body_native_keys.iter();
            let found = crate::brep::resolve_map_selector(keys, *selector, reads_ordinals);
            if consumed && found.is_some_and(|found| found.contested) {
                part.contested_selectors
                    .push(&format!("{blob_name}: {selector}"));
            }
        }
        let no_bodies = !part.sketch_region_bodies_omitted.is_empty() && part.asm.bodies.is_empty();
        let holds_geometry = !part.asm.surfaces.is_empty()
            || !part.asm.points.is_empty()
            || !part.asm.faces.is_empty();
        let mut past_tags = Vec::new();
        if let Some(keys) = selected_body_keys
            .get(blob_name)
            .filter(|_| !no_bodies && holds_geometry)
        {
            past_tags = match map_selectors.get(blob_name) {
                Some(all) => part.retain_current_bodies(ctx, keys, all, reads_ordinals)?,
                None => {
                    part.retain_body_keys(ctx, keys, reads_ordinals)?;
                    Vec::new()
                }
            };
        }
        if let Some(namespace) = qualify_ids
            .then(|| crate::brep::brep_identity_namespace(&candidate.name))
            .flatten()
        {
            if direct_namespace.is_some() {
                crate::brep::graph_ops::qualify_tag_ids(
                    &mut past_tags,
                    cadmpeg_f3d_native::ids::ID_FORMAT,
                    namespace,
                );
            } else {
                past_tags = crate::brep::graph_ops::qualify_tags(ctx, past_tags, namespace)?;
            }
        }
        let given_up = part.give_up_withheld(
            ctx,
            scan,
            &candidate.name,
            if direct_namespace.is_some() {
                None
            } else {
                qualify_ids
                    .then(|| crate::brep::brep_identity_namespace(&candidate.name))
                    .flatten()
            },
        )?;
        let outcome = if no_bodies || *only_history_bodies {
            ModelBrepOutcome::NoPhysicalModel
        } else {
            ModelBrepOutcome::Empty {
                stream: candidate.name.clone(),
            }
        };
        let mut visibilities = Vec::new();
        if no_bodies
            || (part.asm.surfaces.is_empty()
                && part.asm.points.is_empty()
                && part.asm.faces.is_empty())
        {
            return Ok(ModelStream {
                outcome,
                past_tags,
                given_up,
                part: None,
                visibilities,
                resolved_kernel,
            });
        }
        let mut body_selectors = match selected_body_keys.get(blob_name) {
            Some(keys) => {
                let (selectors, contested) = part.body_selectors_for(keys, reads_ordinals);
                for selector in contested {
                    part.contested_selectors
                        .push(&format!("{blob_name}: {selector}"));
                }
                selectors
            }
            None => part.body_selectors(),
        };
        for body in &mut part.asm.bodies {
            if let Some(visibility) = body_selectors
                .get(&body.id)
                .and_then(|selector| body_visibility_for(all_body_visibility, blob_name, *selector))
            {
                body.visible = Some(cadmpeg_f3d_native::records::bodies::body_is_shown(
                    visibility.visible,
                    visibility.display,
                ));
            }
        }
        if *qualify_ids {
            let namespace =
                crate::brep::brep_identity_namespace(&candidate.name).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "BREP entry has no stable blob identity: {}",
                        candidate.name
                    ))
                })?;
            if direct_namespace.is_some() {
                part.qualify_f3d_links(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, namespace)?;
            } else {
                part.qualify_ids(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, namespace)?;
                body_selectors = match selected_body_keys.get(blob_name) {
                    Some(keys) => part.body_selectors_for(keys, reads_ordinals).0,
                    None => part.body_selectors(),
                };
            }
        }
        for body in &part.asm.bodies {
            if let Some((body_selector, visibility)) =
                body_selectors.get(&body.id).and_then(|selector| {
                    body_visibility_for(all_body_visibility, blob_name, *selector)
                        .map(|visibility| (*selector, visibility))
                })
            {
                let id = cadmpeg_f3d_native::ids::native_scoped_id(
                    &candidate.name,
                    "body-visibility",
                    body_selector,
                );

                let visibility = cadmpeg_f3d_native::records::bodies::BodyVisibility::try_from(
                    cadmpeg_f3d_native::records::bodies::BodyVisibilityWire {
                        id,
                        body: body.id.clone(),
                        stream: visibility.stream.clone(),
                        byte_offset: visibility.byte_offset,
                        asm_body_key_offset: visibility.asm_body_key_offset,
                        asm_body_key: body_selector,
                        entity_suffix: visibility.entity_suffix,
                        browser_node_entity: visibility.browser_node_entity,
                        visible: visibility.visible,
                        display: visibility.display,
                    },
                )
                .map_err(CodecError::Malformed)?;
                visibilities.push(visibility);
            }
        }
        Ok(ModelStream {
            outcome,
            past_tags,
            given_up,
            part: Some(part),
            visibilities,
            resolved_kernel,
        })
    }
}

enum BrepFailure {
    Unframed(String),
    AcisBinary,
    Text,
    NoHeader,
}

impl BrepFailure {
    const fn cause(&self) -> Cause {
        match self {
            Self::Unframed(_) | Self::NoHeader => Cause::Unreadable,
            Self::AcisBinary | Self::Text => Cause::Undecoded,
        }
    }
}

impl std::fmt::Display for BrepFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("F3D BREP entry: ")?;
        match self {
            Self::Unframed(reason) => {
                write!(formatter, "its ASM record stream does not frame: {reason}")
            }
            Self::AcisBinary => {
                formatter.write_str("the decoder reads no ACIS binary record stream")
            }
            Self::Text => formatter.write_str("the decoder reads no text kernel stream"),
            Self::NoHeader => formatter.write_str("it stores no kernel stream header"),
        }
    }
}

fn asm_framing(kernel: Option<&KernelFraming>) -> Result<&BinaryHeader, BrepFailure> {
    match kernel {
        Some(KernelFraming::Asm { header, .. }) => Ok(header),
        Some(KernelFraming::Acis(_)) => Err(BrepFailure::AcisBinary),
        Some(KernelFraming::Text { .. }) => Err(BrepFailure::Text),
        None => Err(BrepFailure::NoHeader),
    }
}

const PARALLEL_BREP_BYTES: usize = 16 << 20;

fn try_decode_brep(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    brep_entry: &BrepFacts,
    solved: Option<&container::SolvedBytes>,
    item_workers: usize,
) -> Result<(Result<Brep, BrepFailure>, Option<KernelFraming>), CodecError> {
    if brep_entry.lazy {
        return scan.with_entry_bytes(&brep_entry.name, |bytes| {
            let kernel = KernelFraming::of_stream(bytes);
            let workers = if bytes.len() >= PARALLEL_BREP_BYTES {
                item_workers.max(1)
            } else {
                1
            };
            let decoded = match asm_framing(kernel.as_ref()) {
                Ok(header) => decode_asm_stream(
                    ctx,
                    &brep_entry.name,
                    bytes,
                    container::SolvedEnd::StreamEnd,
                    header,
                    workers,
                )?,
                Err(failure) => Err(failure),
            };
            Ok((decoded, kernel))
        });
    }
    let header = match asm_framing(brep_entry.kernel.as_ref()) {
        Ok(header) => header,
        Err(failure) => return Ok((Err(failure), None)),
    };
    let Some(solved) = solved else {
        return scan.with_entry_bytes(&brep_entry.name, |bytes| {
            let workers = if bytes.len() >= PARALLEL_BREP_BYTES {
                item_workers.max(1)
            } else {
                1
            };
            decode_asm_stream(
                ctx,
                &brep_entry.name,
                bytes,
                container::SolvedEnd::StreamEnd,
                header,
                workers,
            )
            .map(|decoded| (decoded, None))
        });
    };
    let bytes = solved.as_ref();
    let workers = if bytes.len() >= PARALLEL_BREP_BYTES {
        item_workers.max(1)
    } else {
        1
    };
    decode_asm_stream(ctx, &brep_entry.name, bytes, solved.end(), header, workers)
        .map(|decoded| (decoded, None))
}

fn decode_asm_stream(
    ctx: &DecodeContext<'_>,
    name: &str,
    bytes: &[u8],
    end: container::SolvedEnd,
    header: &BinaryHeader,
    workers: usize,
) -> Result<Result<Brep, BrepFailure>, CodecError> {
    let Some(start) = header.record_stream_start(bytes) else {
        return Ok(Err(BrepFailure::Unframed(
            "its header does not frame".to_owned(),
        )));
    };
    let framed = sab::frame_solved_with_workers(ctx, bytes, start, header, workers)
        .and_then(|solved| Ok(solved.refuse_trailing(bytes, header.width)?));
    let (records, unread_tail) = match framed {
        Ok(solved) => {
            let unread_tail = match end {
                container::SolvedEnd::StreamEnd => solved.unread_tail_loss(),
                container::SolvedEnd::History => solved.truncated_tail_loss(),
            };
            (solved.records, unread_tail)
        }
        Err(StreamFailure::Resource(error)) => return Err(error.into()),
        Err(StreamFailure::Operation(error)) => return Err(error.into_codec_error()),
        Err(
            StreamFailure::Parse(error)
            | StreamFailure::Malformed(error)
            | StreamFailure::NotImplemented(error),
        ) => return Ok(Err(BrepFailure::Unframed(error.to_string()))),
    };
    if records.is_empty() {
        return Ok(Err(BrepFailure::Unframed(
            "it stores no solved records".to_owned(),
        )));
    }
    let mut brep = brep::decode_with_workers(
        ctx,
        &records,
        bytes,
        name,
        cadmpeg_f3d_native::ids::ID_FORMAT,
        workers,
    )?;
    if let Some(text) = unread_tail {
        brep.framing_losses
            .push(F3dLossCode::KernelRecordsUnread.note(format!("{name}: {text}")));
    }
    Ok(Ok(brep))
}

fn build_geometry_ir(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    primary_model_brep: &BrepFacts,
    brep: Brep,
    compact: NativeCompact,
) -> Result<
    (
        CadIr,
        std::collections::BTreeMap<String, String>,
        F3dNative,
        AsmTransferRemainder,
    ),
    CodecError,
> {
    fn retain<T>(compact: NativeCompact, arena: &str, rows: Vec<T>) -> Vec<T> {
        if compact.keep_arena(arena) {
            rows
        } else {
            Vec::new()
        }
    }
    let mut ir = CadIr::empty();
    let (source_attributes, tolerances) =
        source_attributes_and_tolerances(scan, Some(primary_model_brep));
    ir.tolerances = tolerances;
    let Brep {
        asm,
        sketch_curve_links,
        persistent_design_links,
        persistent_subentity_tags,
        replaced_subentity_tags: _,
        creation_timestamps,
        sketch_region_bodies_omitted: _,
        ordinal_blobs: _,
        contested_selectors: _,
        framing_losses: _,
    } = brep;
    let (records, remainder) = transfer_typed(ctx, &mut ir, asm)?;
    let native = F3dNative {
        edge_continuities: retain(compact, "edge_continuities", records.edge_continuities),
        edge_ownerships: retain(compact, "edge_ownerships", records.edge_ownerships),
        vertex_ownerships: retain(compact, "vertex_ownerships", records.vertex_ownerships),
        face_sidedness: retain(compact, "face_sidedness", records.face_sidedness),
        face_native_keys: retain(compact, "face_native_keys", records.face_native_keys),
        tolerant_coedge_parameters: retain(
            compact,
            "tolerant_coedge_parameters",
            records.tolerant_coedge_parameters,
        ),
        tolerant_edge_tails: retain(compact, "tolerant_edge_tails", records.tolerant_edge_tails),
        tolerant_vertex_tails: retain(
            compact,
            "tolerant_vertex_tails",
            records.tolerant_vertex_tails,
        ),
        mesh_surface_sentinels: retain(
            compact,
            "mesh_surface_sentinels",
            records.mesh_surface_sentinels,
        ),
        transform_hints: retain(compact, "transform_hints", records.transform_hints),
        body_native_keys: records.body_native_keys,
        wire_topologies: retain(compact, "wire_topologies", records.wire_topologies),
        sketch_curve_links: retain(compact, "sketch_curve_links", sketch_curve_links),
        persistent_design_links,
        persistent_subentity_tags,
        creation_timestamps: retain(compact, "creation_timestamps", creation_timestamps),
        ..F3dNative::default()
    };
    Ok((ir, source_attributes, native, remainder))
}

fn source_attributes_and_tolerances(
    scan: &ContainerScan,
    brep: Option<&BrepFacts>,
) -> (std::collections::BTreeMap<String, String>, Tolerances) {
    let mut attributes = std::collections::BTreeMap::new();
    if let Some(folder) = scan.design_asset_folder() {
        {
            let copy = folder.to_owned();
            attributes.insert("asset_folder".to_owned(), copy);
        }
    }
    if let Some(unit) = crate::design::decode::units::decode_document_length_unit(scan) {
        attributes.insert("modeling_length_unit".to_owned(), unit);
    }

    let mut tolerances = Tolerances::default();
    if let Some(brep) = brep {
        {
            let copy = brep.name.clone();
            attributes.insert("active_brep".to_owned(), copy);
        }
        if let Some(h) = brep.kernel.as_ref().and_then(KernelFraming::model_metadata) {
            if let Some(pf) = &h.product_family {
                {
                    let copy = pf.to_owned();
                    attributes.insert("product_family".to_owned(), copy);
                }
            }
            if let Some(pv) = &h.product_version {
                {
                    let copy = pv.to_owned();
                    attributes.insert("product_version".to_owned(), copy);
                }
            }
            if let Some(sd) = &h.save_date {
                {
                    let copy = sd.to_owned();
                    attributes.insert("save_date".to_owned(), copy);
                }
            }
            h.state_tolerances(&mut tolerances);
        }
    }

    (attributes, tolerances)
}

fn kernel_loss(loss: &AsmLoss<'_>) -> cadmpeg_ir::report::loss::LossNote {
    let (code, message) = match loss {
        AsmLoss::RecordRetained(_)
        | AsmLoss::SurfaceCacheUntyped { .. }
        | AsmLoss::SurfaceFieldsUnprojected { .. }
        | AsmLoss::UseCurveIntervalInvalid { .. }
        | AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. }
        | AsmLoss::RecordsUnread(_)
        | AsmLoss::DuplicateRecordIndices { .. }
        | AsmLoss::PcurveTailFlagsDropped { .. }
        | AsmLoss::PcurveIntervalFallback { .. } => (F3dLossCode::SolvedRecordUntyped, format!("{loss}.")),
        AsmLoss::FaceBoundaryUnstated(_) => (
            F3dLossCode::TopologyFaceBoundaryUnstated,
            format!("ASM {loss}"),
        ),
        AsmLoss::FacesWithoutSurface { .. } => {
            (F3dLossCode::TopologyFacesNotEmitted, format!("{loss}."))
        }
        AsmLoss::SurfaceUndecoded { faces } => (
            F3dLossCode::SurfaceShapeNotDecoded,
            format!(
                "{} face(s) rest on spline/procedural surfaces whose shape was not decoded into a \
             typed carrier (the resolved subtype has no supported solved B-spline cache \
             or evaluable construction); the face, its loops, and trims are emitted with an unknown-geometry \
             surface linking to the preserved record bytes. Topology is transferred; the \
             underlying surface shape is not. Native kinds: {}.",
                faces.values().sum::<usize>(),
                KindCounts(faces)
            ),
        ),
        AsmLoss::SurfaceDelegatedToMesh { .. } => {
            (F3dLossCode::MeshSurfaceSentinel, format!("{loss}."))
        }
        AsmLoss::CurveUndecoded { .. } => {
            (F3dLossCode::ProceduralCurveUndecoded, format!("{loss}."))
        }
        AsmLoss::CurveApproximated(_) => {
            (F3dLossCode::ProceduralCurveApproximated, format!("{loss}."))
        }
        AsmLoss::IntersectionWayAssumed { .. } => {
            (F3dLossCode::IntersectionWayAssumed, format!("{loss}."))
        }
        AsmLoss::PcurveUndecoded { coedges } => (
            F3dLossCode::PcurveUndecoded,
            format!(
                "{} coedge(s) carry an explicit UV pcurve reference with no decodable 2D \
             carrier on the face surface's parameterization; those coedges were emitted \
             without a pcurve. Native kinds: {}.",
                coedges.values().sum::<usize>(),
                KindCounts(coedges)
            ),
        ),
        AsmLoss::BlendSupportPartial { .. } => {
            (F3dLossCode::BlendSupportPartial, format!("{loss}."))
        }
        AsmLoss::HelixAxisAssumed { curves } => (
            F3dLossCode::HelixAxisAssumed,
            format!(
                "{curves} helix curve record(s) store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor."
            ),
        ),
        AsmLoss::UnmappedSupportChart { .. } | AsmLoss::SupportPcurveDropped { .. } => (
            F3dLossCode::ProceduralSupportChartUnresolved,
            loss.to_string(),
        ),
    };
    code.note(message)
}

/// The loss of the Design-referenced BREP `blobs` that the decoder does not
/// read.
fn undecoded_blobs_loss(blobs: &NamedRecords) -> Option<cadmpeg_ir::report::loss::LossNote> {
    F3dLossCode::BrepBlobUndecoded.note_records_if_any(
        blobs,
        "Design-referenced BREP blob(s) could not be decoded.",
    )
}

fn geometry_losses(decoded: &Brep) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let s = &decoded.asm.stats;
    let mut losses = Vec::new();

    if s.nurbs_surfaces > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::NurbsSurfaceCarrier,
            format_args!(
                "{} spline surface record(s) were decoded into NURBS carriers from their inline \
             cached B-spline block.",
                s.nurbs_surfaces
            ),
        );
    }
    if s.nurbs_curves > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::NurbsCurveCarrier,
            format_args!(
                "{} procedural curve record(s) were decoded into NURBS carriers from their inline \
             cached 3D B-spline block.",
                s.nurbs_curves
            ),
        );
    }
    push_named(
        &mut losses,
        F3dLossCode::SketchRegionBodyOmitted,
        &decoded.sketch_region_bodies_omitted,
        "sketch-region body record(s) of a keyless BREP blob are not model bodies and stay in the BREP stream.",
    );
    push_named(
        &mut losses,
        F3dLossCode::BodySelectorAmbiguous,
        &decoded.contested_selectors,
        "body selector(s) name two bodies of their BREP blob, or a body that a lower selector names; the first body stands, and a body that no selector names is left out.",
    );
    losses.extend(decoded.framing_losses.iter().cloned());
    for blob in &decoded.ordinal_blobs {
        push_loss_vec(
            &mut losses,
            F3dLossCode::BodyMapSelectorsOrdinalAssumed,
            format_args!(
                "The Design body maps of BREP blob {blob} name a body twice when their selectors are read as ASM body keys; their selectors are read as the zero-based ordinals of the blob's bodies."
            ),
        );
    }
    let assumed_links = decoded
        .asm
        .attributes
        .iter()
        .filter_map(|attribute| crate::brep::body_link_groups(attribute).ok())
        .flat_map(|(groups, _)| groups)
        .filter(|group| !group.states_length)
        .count();
    if assumed_links > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::BodyLinkLengthAssumed,
            format_args!(
                "{assumed_links} body group(s) of the solved bodies state a length other than the length of their Design id; each is assumed to link that Design entity."
            ),
        );
    }
    losses.extend(settle_losses(decoded.asm.losses(), &[], kernel_loss));
    push_loss_vec(
        &mut losses,
        F3dLossCode::MaterialNotTransferred,
        format_args!(
            "Materials/appearances (.protein assets, ACT/design assignments) were not \
         transferred."
        ),
    );
    losses
}

struct MetadataIr {
    ir: CadIr,
    source_attributes: std::collections::BTreeMap<String, String>,
    unknowns: Vec<UnknownRecord>,
}

fn append_metadata_unknown(
    scan: &ContainerScan<'_>,
    unknowns: &mut Vec<UnknownRecord>,
    brep: &BrepFacts,
) -> Result<(), CodecError> {
    let id = UnknownId::mint(cadmpeg_f3d_native::ids::native_scoped_id(
        &brep.name, "unknown", 0_u64,
    ))
    .map_err(|error| {
        CodecError::malformed(format_args!(
            "F3D BREP name cannot form an unknown-record identity: {error}"
        ))
    })?;
    let digest = match &brep.sha256 {
        Some(sha) => sha.as_str().to_owned(),
        None => scan.with_entry_bytes(&brep.name, |bytes| {
            Ok(cadmpeg_ir::hash::digest::Sha256Digest::digest(bytes)
                .as_str()
                .to_owned())
        })?,
    };
    unknowns.push(UnknownRecord::unavailable(
        id,
        0,
        brep.uncompressed_len,
        digest,
        Vec::new(),
    ));
    Ok(())
}

fn build_metadata_ir(scan: &ContainerScan) -> Result<MetadataIr, CodecError> {
    let mut ir = CadIr::empty();
    let mut unknowns = Vec::new();

    let brep = container::select_fallback_brep(scan);
    let (attributes, tolerances) = source_attributes_and_tolerances(scan, brep);
    ir.tolerances = tolerances;
    if let Some(brep) = brep {
        append_metadata_unknown(scan, &mut unknowns, brep)?;
    }

    Ok(MetadataIr {
        ir,
        source_attributes: attributes,
        unknowns,
    })
}

enum ModelBrepOutcome {
    NotAttempted,
    ExplicitlyEmpty,
    NoPhysicalModel,
    Failed { stream: String },
    Empty { stream: String },
}

fn material_untransferred() -> cadmpeg_ir::report::loss::LossNote {
    F3dLossCode::MaterialNotTransferred.note(
        "Materials/appearances (.protein assets, ACT/design assignments) were not \
             transferred.",
    )
}

fn untransferred_brep(
    scan: &ContainerScan,
    outcome: &ModelBrepOutcome,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let brep_count = container::design_breps(scan).count();
    let selected = container::select_fallback_brep(scan);
    let text_count = container::text_brep_names(scan).count();

    let (geometry, topology) = match outcome {
        ModelBrepOutcome::ExplicitlyEmpty | ModelBrepOutcome::NoPhysicalModel => (
            "No physical model BREP was selected: the modern model-body maps are explicitly empty or name only bodies outside the current model. Snapshot streams contain no selected physical model bodies.".to_owned(),
            "No physical B-rep topology was selected by the model-body maps.".to_owned(),
        ),
        ModelBrepOutcome::Empty { stream } => (
            format!("The selected model BREP stream `{stream}` decoded successfully; the selected model has no surfaces, faces, or points."),
            format!("The selected model BREP stream `{stream}` decoded successfully; no B-rep topology was transferred."),
        ),
        ModelBrepOutcome::Failed { stream } => (
            format!("ASM BREP geometry was not transferred: the selected stream `{stream}` is not a decodable BinaryFile4/BinaryFile8 SAB (or its framing failed)."),
            format!("B-rep topology was not built for the selected stream `{stream}`."),
        ),
        ModelBrepOutcome::NotAttempted => match (brep_count, selected) {
        (0, _) if text_count != 0 => {
            let text_names = join_text_brep_names(scan);
            (
                format!("ASM BREP geometry was not transferred: the document's only geometry carrier is \
                 the text-encoded ASM stream(s) `{text_names}`, and their decode produced no surfaces, \
                 curves, or points."),
                format!("B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not \
                 built from the text-encoded carrier(s) `{text_names}`."),
            )
        }
        (0, _) if !scan.breps.is_empty() => {
            let names = scan
                .breps
                .iter()
                .map(|brep| brep.name.as_str())
                .collect::<Vec<_>>()
                .join("`, `");
            (
                format!(
                    "ASM BREP geometry was not transferred: the selected Design asset declares no ASM \
                     BREP stream; the container holds {} stream(s) outside it (`{names}`).",
                    scan.breps.len()
                ),
                "B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not built: \
                 no BREP stream belongs to the selected Design asset."
                    .to_string(),
            )
        }
        (0, _) => (
            "ASM BREP geometry was not transferred: the container declares no ASM BREP stream, so \
             no surfaces, curves, or points were produced."
                .to_string(),
            "B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not built: \
             the container declares no ASM BREP stream."
                .to_string(),
        ),
        (_, Some(brep)) => (
            format!("ASM BREP geometry was not transferred: the container stream `{}` was not decoded.", brep.name),
            format!("B-rep topology was not built for the container stream `{}`.", brep.name),
        ),
        (_, None) => (
            format!(
                "ASM BREP geometry was not transferred: {brep_count} BREP stream(s) were located, \
                 but none of them is the document's geometry stream. The Design body map that \
                 binds a body to its blob was not read, so the selection is ambiguous."
            ),
            "B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not built: \
             no BREP stream was selected."
                .to_string(),
        ),
        },
    };

    let mut losses = vec![
        F3dLossCode::GeometryNotTransferred.note(geometry),
        F3dLossCode::TopologyNotTransferred.note(topology),
    ];

    if selected.is_none() && matches!(outcome, ModelBrepOutcome::NotAttempted) {
        losses.push(F3dLossCode::MissingGeometryStream.note(
            if brep_count == 0 && text_count != 0 {
                format!(
                    "{text_count} ASM BREP stream(s) are present in the text encoding (.sat/.smt) and \
                     produced no geometry; no binary stream (.smb/.smbh) was found"
                )
            } else if brep_count == 0 && scan.breps.is_empty() {
                "no ASM BREP stream (.smb/.smbh) was found in the container".to_string()
            } else if brep_count == 0 {
                format!(
                    "the selected Design asset declares no ASM BREP stream (.smb/.smbh); the container \
                     holds {} stream(s) outside it",
                    scan.breps.len()
                )
            } else {
                format!(
                    "{brep_count} ASM BREP stream(s) are present, but none of them was selected as \
                     the document's geometry stream"
                )
            },
        ));
    }

    losses
}

fn apply_bodyless_material_losses(
    report: &mut DecodeBody,
    ir: &CadIr,
    inputs: &mut DeferredBodylessInputs,
) {
    reconcile_appearance_loss(
        report,
        ir,
        inputs.has_appearance,
        inputs.decoded_appearances,
    );
    report.losses.append(&mut inputs.material_losses);
}

/// Withdraws the loss of all materials once appearances are decoded, or states
/// in it that no assignment resolved. The other material losses stay.
pub(crate) fn reconcile_appearance_loss(
    report: &mut DecodeBody,
    ir: &CadIr,
    has_topology_assignments: bool,
    decoded: usize,
) {
    if ir.model.appearances.is_empty() {
        return;
    }
    let untransferred = F3dLossCode::MaterialNotTransferred.kind();
    if has_topology_assignments && ir.model.appearance_bindings.is_empty() {
        if decoded == 0 {
            return;
        }
        if let Some(loss) = report
            .losses
            .iter_mut()
            .find(|loss| loss.code == untransferred)
        {
            loss.message = format!(
                "{decoded} Protein appearance asset(s) were decoded, but no topology assignment was resolved."
            );
        }
        return;
    }
    report.losses.retain(|loss| loss.code != untransferred);
}

/// Join per-face appearance assignments to BREP faces through the face GUID
/// carried by each face's `NEUTRON_Material_attrib_def` attribute
/// ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).
pub(crate) fn resolve_face_appearance_bindings(
    ir: &mut CadIr,
    face_assignments: &[materials::FaceAppearanceAssignment],
    placeholders: &std::collections::BTreeSet<cadmpeg_ir::ids::AppearanceId>,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    use materials::appearance_index::{AppearanceIndex, Selection};
    use materials::face_choice::{ChoiceOrigin, FaceChoice};
    use std::collections::{BTreeMap, HashMap};

    if face_assignments.is_empty() {
        return Ok(Vec::new());
    }

    let mut entries_by_guid = BTreeMap::<&str, Vec<&materials::FaceAppearanceAssignment>>::new();
    for assignment in face_assignments {
        entries_by_guid
            .entry(assignment.face_guid.as_str())
            .or_default()
            .push(assignment);
    }

    let mut faces_by_guid = BTreeMap::<&str, Vec<&cadmpeg_ir::ids::FaceId>>::new();
    let mut guid_by_face = BTreeMap::<&cadmpeg_ir::ids::FaceId, &str>::new();
    let mut malformed = NamedRecords::default();
    for attribute in &ir.model.attributes {
        let AttributeTarget::Face(face) = &attribute.target.entity else {
            continue;
        };
        let strings = || {
            attribute.values.iter().filter_map(|value| match value {
                Some(AttributeValue::String(value)) => Some(value.as_str()),
                _ => None,
            })
        };
        let material_name_count = strings()
            .filter(|value| *value == "NEUTRON_Material_attrib_def")
            .count();
        if material_name_count == 0 {
            continue;
        }
        let mut face_guids = strings().filter(|value| {
            cadmpeg_core::text::is_guid_hyphenated(value)
                && value.bytes().all(|byte| !byte.is_ascii_uppercase())
        });
        let (1, Some(face_guid), None) =
            (material_name_count, face_guids.next(), face_guids.next())
        else {
            malformed.push(face.as_str());
            continue;
        };
        if *guid_by_face.entry(face).or_insert(face_guid) != face_guid {
            malformed.push(face.as_str());
            continue;
        }
        faces_by_guid.entry(face_guid).or_default().push(face);
    }
    for faces in faces_by_guid.values_mut() {
        faces.sort_by(Ord::cmp);
        faces.dedup();
    }
    let mut bound_faces = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| {
            let AppearanceTarget::Face(face) = &binding.target.entity else {
                return None;
            };
            Some((face, &binding.appearance))
        })
        .collect::<HashMap<_, _>>();
    let owners = ir.geometry.body_owners();
    let places = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .map(|(index, face)| (&face.id, (index, owners.of_face(face))))
        .collect::<HashMap<_, _>>();
    let appearance_index = AppearanceIndex::new(&ir.model.appearances);
    let shown = |token: &cadmpeg_f3d_native::records::references::DesignVisualToken| {
        appearance_index
            .token(&ir.model.appearances, token)
            .appearance()
    };
    let mut new_bindings = Vec::new();
    let mut colors = Vec::new();
    let mut losses = Vec::new();
    let mut unresolved = NamedRecords::default();
    let mut own_body = NamedRecords::default();
    let mut assumed = NamedRecords::default();
    let mut colorless = NamedRecords::default();
    let mut several = NamedRecords::default();
    let mut assumed_tokens = NamedRecords::default();
    for (face_guid, entries) in entries_by_guid {
        let Some(faces) = faces_by_guid.get(face_guid) else {
            continue;
        };
        let mut unselected = NamedRecords::default();
        for face in faces {
            let place = places.get(*face).copied();
            let choice = FaceChoice::for_face(&entries, place.and_then(|(_, body)| body), shown);
            if let Some((color, (index, _))) = choice.color.zip(place) {
                colors.push((index, color));
            }
            if choice.colors_differ {
                colorless.push(face.as_str());
            }
            let Some(visual_guid) = choice.visual_guid else {
                unselected.push(face.as_str());
                continue;
            };
            match choice.origin {
                ChoiceOrigin::Stated => {}
                ChoiceOrigin::OwnBody => own_body.push(face.as_str()),
                ChoiceOrigin::Assumed => assumed.push(face.as_str()),
            }
            let appearance = match appearance_index.token(&ir.model.appearances, visual_guid) {
                Selection::One(appearance) => appearance,
                Selection::Assumed(appearance) => {
                    assumed_tokens.push(face.as_str());
                    appearance
                }
                Selection::Several => {
                    several.push(face.as_str());
                    continue;
                }
                Selection::Absent => {
                    unresolved.push(face.as_str());
                    continue;
                }
            };
            if placeholders.contains(&appearance.id) {
                unresolved.push(face.as_str());
            }
            if let Some(existing) = bound_faces.get(*face) {
                if *existing != &appearance.id {
                    return Err(CodecError::malformed(format_args!(
                        "F3D face {face} carries conflicting appearance assignments"
                    )));
                }
                continue;
            }

            bound_faces.insert(*face, &appearance.id);
            let target = AppearanceTarget::Face((*face).clone());
            let appearance_id = appearance.id.clone();
            let id = cadmpeg_f3d_native::ids::face_appearance_binding_id(
                face_guid,
                visual_guid.identity_key(),
                face,
            )
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "F3D face appearance binding identity is invalid: {error}"
                ))
            })?;
            new_bindings.push(AppearanceBinding::new(id, target, appearance_id));
        }
        losses.extend(F3dLossCode::FaceAppearanceAmbiguous.note_records_if_any(
                &unselected,
                "face(s) share a material GUID with distinct visual tokens; \
                 the face appearance was not selected. Assignment records remain in the source image.",
            ));
    }
    drop(bound_faces);
    drop(places);
    for (index, color) in colors {
        let target = &mut ir.geometry.faces[index];
        if target.color.is_none() {
            target.color = Some(color);
        }
    }
    ir.model.appearance_bindings.extend(new_bindings);
    losses.extend(F3dLossCode::FaceAppearanceAmbiguous.note_records_if_any(
            &own_body,
            "face(s) share a material GUID with entries that differ and take the one in the record of their own body; that this record gives their appearance is assumed (DR-4320).",
        ));
    losses.extend(F3dLossCode::FaceAppearanceAmbiguous.note_records_if_any(
            &assumed,
            "face(s) take the appearance of an entry, although the record of their own body is not known to store one, stores several that differ, or stores one whose visual token selects no decoded appearance; that the entry applies to them is assumed (DR-4320).",
        ));
    losses.extend(F3dLossCode::FaceAppearanceAmbiguous.note_records_if_any(
            &colorless,
            "face(s) have entries with different colours and state none of these; the assignment records remain in the source image.",
        ));
    losses.extend(F3dLossCode::FaceAppearanceUnresolved.note_records_if_any(
            &unresolved,
            "face(s) name a visual token that no decoded appearance has; the assignment records remain in the source image.",
        ));
    losses.extend(F3dLossCode::FaceAppearanceUnresolved.note_records_if_any(
            &malformed,
            "face material attribute(s) do not name one face GUID, or name another one than an earlier attribute of the face; they select no appearance.",
        ));
    losses.extend(F3dLossCode::FaceAppearanceUnresolved.note_records_if_any(
            &several,
            "face(s) name a visual token that several decoded appearances have, which differ (DR-4246A); the assignment records remain in the source image.",
        ));
    losses.extend(F3dLossCode::VisualTokenAssumed.note_records_if_any(
            &assumed_tokens,
            "face(s) name a visual token that several decoded appearances have, and take the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A).",
        ));
    Ok(losses)
}

pub(crate) fn unread_face_appearance_loss(
    ir: &CadIr,
    unread: &std::collections::BTreeSet<String>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};

    if unread.is_empty() {
        return None;
    }
    let mut faces = std::collections::BTreeSet::new();
    for attribute in &ir.model.attributes {
        let AttributeTarget::Face(face) = &attribute.target.entity else {
            continue;
        };
        let strings = || {
            attribute.values.iter().filter_map(|value| match value {
                Some(AttributeValue::String(value)) => Some(value),
                _ => None,
            })
        };
        if strings().any(|value| value == "NEUTRON_Material_attrib_def")
            && strings().any(|value| unread.contains(value))
        {
            faces.insert(face);
        }
    }
    let bound = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            matches!(&binding.target.entity, AppearanceTarget::Face(face) if faces.contains(face))
        })
        .count();
    (!faces.is_empty()).then(|| {
        F3dLossCode::FaceAppearanceUnread.note(format!(
            "{} face(s) have an appearance entry that is not read: the version of its record, its library, its selector, or another member has no known form, or its colour differs from that of its appearance (DR-4320). {bound} of them take the appearance of another entry. The entries remain in the source image. Records: {}.",
            faces.len(),
            faces.iter().map(|face| face.as_str()).collect::<NamedRecords>()
        ))
    })
}

fn apply_body_opacities(
    ir: &mut CadIr,
    visibilities: &[cadmpeg_f3d_native::records::bodies::BodyVisibility],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let assumed = visibilities
        .iter()
        .filter(|visibility| {
            visibility
                .display
                .is_some_and(cadmpeg_f3d_native::records::bodies::BodyDisplay::is_assumed)
        })
        .map(|visibility| visibility.body.as_str())
        .collect::<NamedRecords>();
    losses.extend(F3dLossCode::BodyDisplayAssumed.note_records_if_any(
            &assumed,
            &format!(
                "body or bodies are hidden or translucent by a body-presentation record of a type version other than {}; its display members are assumed to mean what they mean in that version (DR-4238).",
                cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_VERSION
            ),
        ));
    let opacities = visibilities
        .iter()
        .filter_map(|visibility| Some((&visibility.body, visibility.display?.opacity)))
        .filter(|(_, opacity)| *opacity < 1.0)
        .map(|(body, opacity)| (body.as_ref(), f64::from(opacity)))
        .collect::<std::collections::HashMap<&cadmpeg_ir::ids::Identity, _>>();
    if opacities.is_empty() {
        return losses;
    }
    let display = cadmpeg_ir::display::DisplayIndex::of(ir);
    let mut transparent = NamedRecords::default();
    let mut faded = |id: &cadmpeg_ir::ids::Identity, opacity: f64| {
        let color = display.stated(id)?.color?;
        if color.a() < 1.0 {
            transparent.push(id.as_str());
        }
        color.with_alpha(color.a() * opacity)
    };
    let faces = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .filter_map(|(at, face)| {
            let opacity = opacities.get(display.body(&face.id)?)?;
            Some((at, faded(face.id.as_ref(), *opacity)?))
        })
        .collect::<Vec<_>>();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(at, body)| {
            let opacity = opacities.get(body.id.as_ref())?;
            Some((at, faded(body.id.as_ref(), *opacity)))
        })
        .collect::<Vec<_>>();
    if !faces.is_empty() {
        losses.push(F3dLossCode::BodyDisplayAssumed.note(format!(
            "The opacity of a body is assumed to apply to the colours of its {} painted face(s) (DR-4238). Records: {}.",
            faces.len(),
            faces
                .iter()
                .map(|(at, _)| ir.geometry.faces[*at].id.as_str())
                .collect::<NamedRecords>()
        )));
    }
    for (at, color) in faces {
        ir.geometry.faces[at].color = Some(color);
    }
    let mut colorless = NamedRecords::default();
    for (at, color) in bodies {
        match color {
            Some(color) => ir.geometry.bodies[at].color = Some(color),
            None => colorless.push(ir.geometry.bodies[at].id.as_str()),
        }
    }
    if !transparent.is_empty() {
        losses.push(F3dLossCode::BodyDisplayAssumed.note(format!(
            "The opacity of a body is assumed to multiply the alpha of {} body or face colour(s) that are transparent themselves (DR-4238). Records: {transparent}.",
            transparent.count()
        )));
    }
    losses.extend(F3dLossCode::BodyOpacityNative.note_records_if_any(
            &colorless,
            "translucent body or bodies have no display colour to hold their opacity; it is retained natively.",
        ));
    losses
}

#[cfg(test)]
pub(crate) fn apply_body_presentation_names(
    ir: &mut CadIr,
    scan: &ContainerScan,
    body_bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut stream_entity_names =
        std::collections::BTreeMap::<(String, u64), Option<String>>::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(metadata) =
            crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
        else {
            continue;
        };
        let presentations = crate::design::decode::presentation::scan_body_presentations(
            scan,
            &entry.name,
            bytes,
            &metadata,
        )?;
        crate::design::decode::presentation::collect_body_presentation_names(
            &entry.name,
            &presentations,
            &mut stream_entity_names,
        );
    }
    Ok(apply_body_presentation_names_map(
        ir,
        &stream_entity_names,
        body_bindings,
    ))
}

pub(crate) fn apply_body_presentation_names_map(
    ir: &mut CadIr,
    stream_entity_names: &std::collections::BTreeMap<(String, u64), Option<String>>,
    body_bindings: &[cadmpeg_f3d_native::records::bodies::DesignBodyBinding],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let mut bindings_by_owner = std::collections::HashMap::<
        (&str, u64),
        Vec<&cadmpeg_f3d_native::records::bodies::DesignBodyBinding>,
    >::new();
    for binding in body_bindings {
        bindings_by_owner
            .entry((binding.stream(), binding.entity_suffix))
            .or_default()
            .push(binding);
    }

    let mut body_names =
        std::collections::BTreeMap::<cadmpeg_ir::ids::BodyId, Option<&String>>::new();
    for ((stream, entity_suffix), candidate) in stream_entity_names {
        let Some(name) = candidate else {
            losses.push(F3dLossCode::BodyDisplayNameAmbiguous.note(format!(
                "Body presentations in {stream} assign conflicting display names to entity suffix {entity_suffix}."
            )));
            if let Some(bindings) = bindings_by_owner.get(&(stream.as_str(), *entity_suffix)) {
                for body_id in bindings.iter().filter_map(|b| b.body.as_ref()) {
                    body_names.insert(body_id.clone(), None);
                }
            }
            continue;
        };
        let Some(bindings) = bindings_by_owner.get(&(stream.as_str(), *entity_suffix)) else {
            continue;
        };
        if bindings.len() > 1 {
            if bindings.iter().any(|b| b.body.is_some()) {
                losses.push(F3dLossCode::BodyDisplayNameAmbiguous.note(format!(
                    "Body presentation display name {name:?} for {stream} entity suffix {entity_suffix} matches {} body bindings.",
                    bindings.len()
                )));
                for body_id in bindings.iter().filter_map(|b| b.body.as_ref()) {
                    body_names.insert(body_id.clone(), None);
                }
            }
            continue;
        }
        let Some(body_id) = &bindings[0].body else {
            continue;
        };
        insert_agreeing(&mut body_names, body_id.clone(), name, |existing, name| {
            if existing != name {
                losses.push(F3dLossCode::BodyDisplayNameAmbiguous.note(format!(
                        "Model body {body_id} receives conflicting presentation display names {existing:?} and {name:?}."
                    )));
            }
            existing == name
        });
    }

    for body in &mut ir.geometry.bodies {
        if let Some(Some(name)) = body_names.get(&body.id) {
            if body.name.is_none() {
                body.name = Some((*name).clone());
            }
        }
    }
    losses
}

pub(crate) mod design_intent;
pub(crate) mod joint_descent;
mod prereqs;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod deferred_annotation_parity_tests {
    use super::*;

    #[test]
    fn deferred_standalone_tag_matches_known_source_backed_arenas() {
        for arena in [
            "design_dimension_locus_pairs",
            "design_dimension_annotation_frames",
            "design_dimension_presentation_frames",
            "design_dimension_locus_groups",
            "design_dimension_null_locus_pairs",
            "design_sketch_placements",
        ] {
            assert!(F3dNative::is_source_backed_arena(arena));
            assert!(deferred_standalone_annotation_tag(arena).is_some());
        }
        assert!(deferred_standalone_annotation_tag("design_parameters").is_none());
        assert!(deferred_standalone_annotation_tag("asm_histories").is_none());
        assert!(deferred_standalone_annotation_tag("asm_delta_states").is_none());
    }
}

#[cfg(test)]
mod bulk_provenance_tests {
    use super::*;

    struct Row {
        id: String,
    }

    fn streams() -> std::collections::HashMap<String, StreamHandle> {
        ["f3d:alpha", "f3d:gamma"]
            .into_iter()
            .map(|name| {
                let stream = cadmpeg_ir::StreamName::try_from(name.to_owned()).expect("stream");
                (name.to_owned(), StreamHandle::new(stream))
            })
            .collect()
    }

    fn seeded(streams: &std::collections::HashMap<String, StreamHandle>) -> AnnotationBuilder {
        let mut builder = AnnotationBuilder::new();
        let key = cadmpeg_ir::ids::Identity::new("f3d:alpha:recipe#1").expect("identity");
        builder.note(&key, &streams["f3d:gamma"], 7, Some("seed"));
        builder.exactness(&key, cadmpeg_ir::Exactness::Inferred);
        builder
    }

    fn rows(ids: &[&str]) -> Vec<Row> {
        ids.iter()
            .map(|id| Row {
                id: (*id).to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_bulk_family_notes_what_notes_in_row_order_note() {
        let streams = streams();
        let family = rows(&[
            "f3d:alpha:recipe#3",
            "f3d:alpha:recipe#1",
            "f3d:beta:recipe#2",
            "f3d:gamma:recipe#0",
            "f3d:alpha:recipe#3",
            "f3d:gamma:recipe#9",
            "f3d:alpha:recipe#1",
        ]);
        let mut expected = seeded(&streams);
        for row in &family {
            let key = cadmpeg_ir::ids::Identity::new(&row.id).expect("identity");
            note_source_annotation(&mut expected, &streams, key, &row.id, "construction_recipe");
        }
        let expected = expected.build();
        assert_eq!(expected.provenance.len(), 4);
        assert_eq!(
            expected.provenance["f3d:alpha:recipe#1"].tag.as_deref(),
            Some("construction_recipe")
        );
        assert!(!expected.exactness().is_empty());

        for min_chunk in [1, 2, 3, NOTE_FAMILY_CHUNK] {
            let mut bulk = seeded(&streams);
            note_source_family(
                &mut bulk,
                &streams,
                &family,
                "construction_recipe",
                |row| row.id.as_str(),
                min_chunk,
            )
            .expect("valid ids");
            assert_eq!(bulk.build(), expected, "chunk {min_chunk}");
        }
    }

    #[test]
    fn a_bulk_family_refuses_an_invalid_id_as_the_row_notes_do() {
        let streams = streams();
        let family = rows(&["f3d:alpha:recipe#0", "f3d:alpha:two words#1"]);
        let mut builder = seeded(&streams);
        let error = note_source_family(
            &mut builder,
            &streams,
            &family,
            "construction_recipe",
            |row| row.id.as_str(),
            1,
        )
        .expect_err("the second id is not an identity");
        let row_error = cadmpeg_ir::ids::Identity::new(family[1].id.as_str())
            .map_err(CodecError::malformed)
            .expect_err("the row notes refuse it too");
        assert_eq!(error.to_string(), row_error.to_string());
    }

    fn synthetic_asm_header(flags: u32) -> Vec<u8> {
        let mut bytes = Vec::from(b"ASM BinaryFile4".as_slice());
        for value in [21_800_u32, 0, 2, flags] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ASM", "218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(b"\x0d\x04body\x0c");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        bytes
    }

    #[test]
    fn decode_asm_stream_records_unread_tail_loss_on_truncated_sab() {
        let mut bytes = synthetic_asm_header(0);
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let header = cadmpeg_asm::asm_header::parse(&bytes).expect("ASM header");
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let brep = super::decode_asm_stream(
            &ctx,
            "synthetic.smbh",
            &bytes,
            super::container::SolvedEnd::StreamEnd,
            &header,
            1,
        )
        .expect("decode succeeds")
        .unwrap_or_else(|failure| panic!("expected partial decode, got {failure}"));
        let loss = brep
            .framing_losses
            .iter()
            .find(|loss| loss.code == crate::loss::F3dLossCode::KernelRecordsUnread.kind())
            .expect("unread tail loss must be recorded");
        assert!(loss.message.contains("truncated"), "{}", loss.message);
    }

    #[test]
    fn decode_asm_stream_history_slice_with_end_record_gives_no_unread_loss() {
        // flags = 1 (HISTORY_PARTITION_FLAG) marks a history partition (delta_state + End-of-ASM-data).
        let mut full = synthetic_asm_header(1);
        let cut = full.len();
        full.extend_from_slice(b"\x0d\x0bdelta_state\x11");
        full.extend_from_slice(b"\x0d\x0fEnd-of-ASM-data");
        let header = cadmpeg_asm::asm_header::parse(&full).expect("ASM header");
        assert_eq!(header.solved_record_limit(&full), Some(cut));

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &full,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let brep = super::decode_asm_stream(
            &ctx,
            "synthetic.smbh",
            &full[..cut],
            super::container::SolvedEnd::History,
            &header,
            1,
        )
        .expect("decode succeeds")
        .unwrap_or_else(|failure| panic!("expected clean decode, got {failure}"));
        assert!(
            brep.framing_losses
                .iter()
                .all(|loss| loss.code != crate::loss::F3dLossCode::KernelRecordsUnread.kind()),
            "unexpected framing losses: {:?}",
            brep.framing_losses
        );
    }

    #[test]
    fn decode_asm_stream_history_slice_cut_mid_record_still_reports_loss() {
        let mut bytes = synthetic_asm_header(1);
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let header = cadmpeg_asm::asm_header::parse(&bytes).expect("ASM header");
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let brep = super::decode_asm_stream(
            &ctx,
            "synthetic.smbh",
            &bytes,
            super::container::SolvedEnd::History,
            &header,
            1,
        )
        .expect("decode succeeds")
        .unwrap_or_else(|failure| panic!("expected partial decode, got {failure}"));
        assert!(
            brep.framing_losses
                .iter()
                .any(|loss| loss.code == crate::loss::F3dLossCode::KernelRecordsUnread.kind()),
            "expected unread loss on mid-record cut, got {:?}",
            brep.framing_losses
        );
    }

    #[test]
    fn decode_asm_stream_without_history_and_without_end_record_reports_loss() {
        let bytes = synthetic_asm_header(0);
        let header = cadmpeg_asm::asm_header::parse(&bytes).expect("ASM header");
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let brep = super::decode_asm_stream(
            &ctx,
            "synthetic.smb",
            &bytes,
            super::container::SolvedEnd::StreamEnd,
            &header,
            1,
        )
        .expect("decode succeeds")
        .unwrap_or_else(|failure| panic!("expected partial decode, got {failure}"));
        assert!(
            brep.framing_losses
                .iter()
                .any(|loss| loss.code == crate::loss::F3dLossCode::KernelRecordsUnread.kind()),
            "expected unread loss when end record is missing, got {:?}",
            brep.framing_losses
        );
    }
}
