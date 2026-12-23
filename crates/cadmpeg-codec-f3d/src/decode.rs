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

#![cfg_attr(
    test,
    allow(clippy::default_trait_access, clippy::field_reassign_with_default)
)]
mod act_roles;
mod cam;

use std::borrow::Cow;

use cadmpeg_core::decode::u64_from_index;

use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::native::NativeToken;

use cadmpeg_core::container::ContainerRole;

use crate::native::F3dNative;
use cadmpeg_asm::brep::transfer::{transfer_typed, AsmTransferRemainder};
use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::{
    loss::{LossCategory, LossTaxonomy},
    Severity,
};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};
use cadmpeg_ir::unknown::UnknownRecord;

use crate::brep::{self, Brep};
use crate::container::{self, BrepFacts, ContainerScan};
use crate::loss::F3dLossCode;
use crate::materials;
use crate::records::feature::scope_joint::ScopeJoint;
use cadmpeg_asm::{asm_header, sab};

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
        if parameter.kind() == crate::records::parameters::DesignParameterKind::Dimension {
            let stream =
                crate::ids::native_stream(&parameter.id).unwrap_or(crate::ids::DEFAULT_STREAM);
            dimensions
                .entry((stream, parameter.record_index))
                .and_modify(|unique| *unique = None)
                .or_insert(Some(parameter));
        }
    }
    let mut parameters_by_id = std::collections::HashSet::new();
    for owner in &native.design_parameter_owners {
        let stream = crate::ids::native_stream(owner.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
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

/// Design records that the dimension-companion count reads.
struct DimensionCompanionSources<'a> {
    parameters: &'a [crate::records::parameters::DesignParameter],
    owners: &'a [crate::records::parameters::DesignParameterOwner],
    companions: &'a [crate::records::parameters::DesignParameterCompanion],
    locus_pairs: &'a crate::records::dimension_locus_arenas::DesignDimensionLocusPairs,
    annotation_frames: &'a [crate::records::dimensions::DesignDimensionAnnotationFrame],
    locus_groups: &'a [crate::records::dimensions::DesignDimensionLocusGroup],
    null_locus_pairs: &'a crate::records::dimension_locus_arenas::DesignDimensionNullLocusPairs,
    recipe_records: &'a [crate::records::dimensions::DesignDimensionRecipeRecord],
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

    #[cfg(test)]
    fn from_native(native: &'a F3dNative) -> Self {
        Self {
            parameters: &native.design_parameters,
            owners: &native.design_parameter_owners,
            companions: &native.design_parameter_companions,
            locus_pairs: &native.design_dimension_locus_pairs,
            annotation_frames: &native.design_dimension_annotation_frames,
            locus_groups: &native.design_dimension_locus_groups,
            null_locus_pairs: &native.design_dimension_null_locus_pairs,
            recipe_records: &native.design_dimension_recipe_records,
        }
    }
}

fn unresolved_dimension_companion_count(
    sources: &DimensionCompanionSources<'_>,
    sketches: &crate::design::sketches::Sketches,
) -> usize {
    use std::collections::{HashMap, HashSet};

    let mut parameters = HashMap::new();

    for parameter in sources.parameters {
        parameters.insert(
            (
                crate::ids::native_stream(&parameter.id).unwrap_or(crate::ids::DEFAULT_STREAM),
                parameter.record_index,
            ),
            parameter.kind(),
        );
    }
    let mut dimension_owners = HashSet::new();
    for owner in sources.owners {
        let stream = crate::ids::native_stream(owner.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
        if parameters.get(&(stream, owner.parameter_record_index()))
            == Some(&crate::records::parameters::DesignParameterKind::Dimension)
            && !dimension_owners.contains(&(stream, owner.record_index()))
        {
            dimension_owners.insert((stream, owner.record_index()));
        }
    }
    let mut typed = HashSet::new();
    let mut insert_typed = |key| {
        if !typed.contains(&key) {
            typed.insert(key);
        }
    };
    for pair in sources.locus_pairs {
        insert_typed((
            crate::ids::native_stream(&pair.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            pair.companion_record_index,
        ));
        insert_typed((
            crate::ids::native_stream(&pair.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            pair.governing_companion_record_index,
        ));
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
        .collect::<HashSet<_>>();
    for frame in sources
        .annotation_frames
        .iter()
        .filter(|frame| frame.typed_paired_flag().is_none() || related.contains(frame.id.as_str()))
    {
        insert_typed((
            crate::ids::native_stream(&frame.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            frame.governing_companion_record_index,
        ));
    }
    for group in sources.locus_groups {
        insert_typed((
            crate::ids::native_stream(&group.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            group.companion_record_index,
        ));
    }
    for pair in sources.null_locus_pairs {
        insert_typed((
            crate::ids::native_stream(&pair.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            pair.companion_record_index,
        ));
        insert_typed((
            crate::ids::native_stream(&pair.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            pair.governing_companion_record_index,
        ));
    }
    for record in sources.recipe_records {
        insert_typed((
            crate::ids::native_stream(&record.id).unwrap_or(crate::ids::DEFAULT_STREAM),
            record.companion_record_index,
        ));
    }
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
                    insert_typed((
                        crate::ids::native_stream(native_ref).unwrap_or(crate::ids::DEFAULT_STREAM),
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
            let stream =
                crate::ids::native_stream(companion.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
            companion
                .payload()
                .is_some_and(|payload| payload.byte_length() > 0)
                && dimension_owners.contains(&(stream, companion.owner_record_index()))
                && !typed.contains(&(stream, companion.record_index()))
        })
        .count()
}

fn report_unresolved_dimension_companions(report: &mut DecodeBody, count: usize) {
    if count != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::DimensionCompanionUntyped,
            format_args!(
                "{count} payload-bearing Design dimension companion(s) were retained without a typed locus frame."
            ),
        );
    }
}

fn report_unresolved_configuration_rules(
    report: &mut DecodeBody,
    configurations: &[crate::records::configuration::DesignConfiguration],
    unbound_roots: usize,
) {
    if unbound_roots != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ConfigurationActiveRowUnbound,
            format_args!(
                "{unbound_roots} Design configuration root record(s) were retained without an admitted active row of a unique table document."
            ),
        );
    }
    let count =
        crate::design::configurations::unresolved_configuration_member_count(configurations);
    if count != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ConfigurationMemberUnassigned,
            format_args!(
                "{count} Design configuration JSON member(s) were retained without assigned neutral configuration semantics."
            ),
        );
    }
}

fn report_untyped_material_distances(report: &mut DecodeBody, count: usize) {
    if count != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::MaterialDistanceUnitUntyped,
            format_args!(
                "{count} Protein texture Distance property value(s) retain an untyped unit tag; their typed texture carriers were omitted."
            ),
        );
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DesignProjectionGaps {
    unresolved_body_bindings: usize,
    history_only_body_bindings: usize,
    assumed_reference_image_flags: usize,
    unresolved_parameter_owners: usize,
    untyped_parameter_units: usize,
    native_sketch_relations: usize,
    native_equal_ellipses: usize,
    withheld_equal_ellipse_groups: usize,
    one_operand_offset_frames: usize,
    native_dimensions: usize,
    unprojected_sketch_placements: usize,
    unprojected_sketch_points: usize,
    unprojected_sketch_curves: usize,
    unprojected_sketch_surfaces: usize,
    unprojected_sketch_texts: usize,
    unprojected_sketch_text_styles: usize,
    unprojected_sketch_relations: usize,
    unprojected_sketch_pattern_states: usize,
    unprojected_sketch_flags: usize,
    unprojected_dimensions: usize,
    unrepaired_lost_edge_references: usize,
    unplaced_linked_scopes:
        Vec<crate::design::feature_project::reverse_normal::UnplacedLinkedScope>,
    record_ordered_linked_scopes:
        Vec<crate::design::feature_project::reverse_normal::RecordOrderedLinkedScope>,
}

fn design_projection_gaps(
    native: &F3dNative,
    sketches: &crate::design::sketches::Sketches,
) -> Result<DesignProjectionGaps, CodecError> {
    let scope_keys = native
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| Some((crate::ids::native_stream(&scope.id)?, scope.record_index)))
        .collect::<std::collections::HashSet<_>>();
    let resolved_owners = native
        .design_parameter_owners
        .iter()
        .filter_map(|owner| {
            let stream = crate::ids::native_stream(owner.id())?;
            scope_keys
                .contains(&(stream, owner.scope_record_index()))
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
    let mut native_sketch_relations = 0;
    let mut native_equal_ellipses = 0;
    let mut native_dimensions = 0;
    for constraint in &sketches.constraints {
        let crate::design::sketches::SketchConstraintDefinition::Native {
            native_kind,
            operands,
            ..
        } = &constraint.definition
        else {
            continue;
        };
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
                native_equal_ellipses += 1;
            } else {
                native_sketch_relations += 1;
            }
        } else {
            native_dimensions += 1;
        }
    }
    let elliptical_records = native
        .sketch_curve_identities
        .iter()
        .filter(|curve| ellipses.contains(curve.id.as_str()))
        .filter_map(|curve| Some((crate::ids::native_stream(&curve.id)?, curve.record_index)))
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
            let Some(stream) = crate::ids::native_stream(&group.id) else {
                return false;
            };
            group.state == 0
                && crate::records::sketch_relations::constraint_kinds_from_state(u64::from(
                    group.owner_role,
                ))
                .0 == [crate::records::sketch_relations::SketchConstraintKind::Equal]
                && typed_constraint_refs.contains(group.id.as_str())
                && group.loci.iter().any(|locus| {
                    elliptical_records.contains(&(stream, locus.geometry_record_index))
                })
        })
        .count();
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
        .count();
    for constraint in &sketches.spatial_constraints {
        if !matches!(
            constraint.definition,
            crate::design::sketches::SpatialSketchConstraintDefinition::Native { .. }
        ) {
            continue;
        }
        if constraint
            .native_ref
            .as_deref()
            .is_some_and(|native_ref| native_sketch_relation_ids.contains(native_ref))
        {
            native_sketch_relations += 1;
        } else {
            native_dimensions += 1;
        }
    }

    let authored_scopes =
        match crate::design::feature_project::scope_order::authored_scope_ordinals_per_stream(
            &native.design_parameter_scopes,
            &native.design_feature_timelines,
        ) {
            Ok(scopes) => Some(scopes),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => None,
        };
    let unplaced_linked_scopes = authored_scopes
        .as_ref()
        .map(|ordinals| {
            crate::design::feature_project::reverse_normal::unplaced_linked_scopes(
                &native.design_parameter_scopes,
                ordinals,
            )
        })
        .unwrap_or_default();
    let record_ordered_linked_scopes = authored_scopes
        .as_ref()
        .map(|ordinals| {
            crate::design::feature_project::reverse_normal::record_ordered_linked_scopes(
                &native.design_parameter_scopes,
                &native.design_feature_timelines,
                ordinals,
            )
        })
        .unwrap_or_default();
    let mut gaps = DesignProjectionGaps {
        unplaced_linked_scopes,
        record_ordered_linked_scopes,
        assumed_reference_image_flags: native
            .design_canvas_images
            .iter()
            .filter(|image| image.geometry().flag_assumed())
            .count(),
        unresolved_body_bindings: native
            .design_body_bindings
            .iter()
            .filter(|binding| binding.body.is_none() && !binding.history_only)
            .count(),
        history_only_body_bindings: native
            .design_body_bindings
            .iter()
            .filter(|binding| binding.history_only)
            .count(),
        unresolved_parameter_owners: native
            .design_parameters
            .iter()
            .filter(|parameter| {
                let Some(owner_record_index) = parameter.owner_record_index() else {
                    return false;
                };
                let Some(stream) = crate::ids::native_stream(&parameter.id) else {
                    return true;
                };
                !resolved_owners.contains(&(stream, owner_record_index))
            })
            .count(),
        untyped_parameter_units: crate::design::parameters::untyped_parameter_unit_count(
            &native.design_parameters,
        ),
        native_sketch_relations,
        native_equal_ellipses,
        withheld_equal_ellipse_groups,
        one_operand_offset_frames,
        native_dimensions,
        unprojected_sketch_placements: native
            .design_sketch_placements
            .iter()
            .filter(|placement| !projected_sketch_refs.contains(placement.id.as_str()))
            .count(),
        unprojected_sketch_points: native
            .sketch_points
            .iter()
            .filter(|point| {
                point.owner_reference.is_some()
                    && !projected_sketch_entity_refs.contains(point.id.as_str())
            })
            .count(),
        unprojected_sketch_curves: native
            .sketch_curve_identities
            .iter()
            .filter(|curve| {
                curve.owner_reference.is_some()
                    && !projected_sketch_entity_refs.contains(curve.id.as_str())
            })
            .count(),
        unprojected_sketch_surfaces: native
            .sketch_surfaces
            .iter()
            .filter(|surface| {
                surface.owner_reference.is_some()
                    && !projected_sketch_entity_refs.contains(surface.id.as_str())
            })
            .count(),
        unprojected_sketch_texts: native
            .sketch_texts
            .iter()
            .filter(|text| {
                !projected_sketch_entity_refs.contains(text.id.as_str())
                    && crate::design::decode::sketch::sketch_text_neutral_state(text) != Some(false)
            })
            .count(),
        unprojected_sketch_text_styles: native
            .sketch_texts
            .iter()
            .filter(|text| {
                !projected_sketch_entity_refs.contains(text.id.as_str())
                    && crate::design::decode::sketch::sketch_text_neutral_state(text) == Some(false)
            })
            .count(),
        unprojected_sketch_relations: native
            .sketch_relations
            .iter()
            .filter(|relation| {
                !projected_constraint_refs.contains(relation.id.as_str())
                    && crate::design::decode::sketch::sketch_pattern_neutral_state(relation)
                        != Some(false)
            })
            .count(),
        unprojected_sketch_pattern_states: native
            .sketch_relations
            .iter()
            .filter(|relation| {
                !projected_constraint_refs.contains(relation.id.as_str())
                    && crate::design::decode::sketch::sketch_pattern_neutral_state(relation)
                        == Some(false)
            })
            .count(),
        unprojected_sketch_flags: native
            .design_sketch_placements
            .iter()
            .filter(|placement| {
                placement
                    .visibility
                    .is_some_and(|visibility| visibility.sketch_flag)
            })
            .count(),
        unprojected_dimensions: {
            let container_only = container_only_dimension_parameters(native);
            let relation_bearing_companions = native
                .design_parameter_companions
                .iter()
                .filter(|companion| {
                    companion
                        .payload()
                        .is_some_and(|payload| payload.byte_length() > 0)
                })
                .filter_map(|companion| {
                    Some((
                        crate::ids::native_stream(companion.id())?,
                        companion.record_index(),
                    ))
                })
                .chain(
                    native
                        .design_dimension_locus_pairs
                        .iter()
                        .filter_map(|pair| {
                            Some((
                                crate::ids::native_stream(&pair.id)?,
                                pair.governing_companion_record_index,
                            ))
                        }),
                )
                .chain(
                    native
                        .design_dimension_null_locus_pairs
                        .iter()
                        .filter_map(|pair| {
                            Some((
                                crate::ids::native_stream(&pair.id)?,
                                pair.governing_companion_record_index,
                            ))
                        }),
                )
                .chain(
                    native
                        .design_dimension_annotation_frames
                        .iter()
                        .filter_map(|frame| {
                            Some((
                                crate::ids::native_stream(&frame.id)?,
                                frame.governing_companion_record_index,
                            ))
                        }),
                )
                .chain(
                    native
                        .design_dimension_locus_groups
                        .iter()
                        .filter_map(|group| {
                            Some((
                                crate::ids::native_stream(&group.id)?,
                                group.companion_record_index,
                            ))
                        }),
                )
                .chain(
                    native
                        .design_dimension_recipe_records
                        .iter()
                        .filter_map(|record| {
                            Some((
                                crate::ids::native_stream(&record.id)?,
                                record.companion_record_index,
                            ))
                        }),
                )
                .collect::<std::collections::HashSet<_>>();
            let relation_bearing_parameters = native
                .design_parameter_owners
                .iter()
                .filter_map(|owner| {
                    let stream = crate::ids::native_stream(owner.id())?;
                    relation_bearing_companions
                        .contains(&(stream, owner.companion_record_index()))
                        .then_some((stream, owner.parameter_record_index()))
                })
                .collect::<std::collections::HashSet<_>>();
            native
                .design_parameters
                .iter()
                .try_fold(0usize, |count, parameter| {
                    let stream = crate::ids::native_stream(&parameter.id)
                        .unwrap_or(crate::ids::DEFAULT_STREAM);
                    if parameter.kind()
                        != crate::records::parameters::DesignParameterKind::Dimension
                        || !relation_bearing_parameters.contains(&(stream, parameter.record_index))
                    {
                        return Ok(count);
                    }
                    let id = crate::record_ids::neutral_parameter_id(parameter);
                    Ok::<_, CodecError>(
                        count
                            + usize::from(
                                !projected_dimension_parameters.contains(&id)
                                    && !container_only.contains(&id),
                            ),
                    )
                })?
        },
        ..DesignProjectionGaps::default()
    };
    let repaired_lost_edge_reference_ids = native
        .design_construction_operand_groups
        .iter()
        .filter(|group| {
            group.selected.as_ref().is_some_and(|selected| {
                selected.entity == crate::records::topology::construction::DesignGroupEntity::Edge
                    && !selected.slots.is_empty()
            })
        })
        .flat_map(|group| group.lost_edge_references.iter().map(String::as_str))
        .collect::<std::collections::HashSet<_>>();
    gaps.unrepaired_lost_edge_references = native
        .lost_edge_references
        .iter()
        .filter(|reference| !repaired_lost_edge_reference_ids.contains(reference.id.as_str()))
        .count();
    Ok(gaps)
}

fn refresh_parameter_unit_loss(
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
    let mut count = 0;
    for parameter in namespace
        .arena_iter_as_for_decode::<crate::records::parameters::DesignParameter>(
            ctx,
            "design_parameters",
        )
    {
        let parameter = parameter?;
        if !typed.contains(parameter.id.as_str())
            && crate::design::parameters::untyped_parameter_unit_count(std::slice::from_ref(
                &parameter,
            )) != 0
        {
            count += 1;
        }
    }
    if count == 0 {
        losses.remove(at);
    } else {
        losses[at] = F3dLossCode::ParameterUnitUntyped.note(format!("{count} decoded Design parameter(s) retain unit tokens without a settled neutral quantity kind."));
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

/// Part kind of a Design parameter frame that matches no parameter grammar.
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
                crate::loss::give_up_error(
                    Cause::Undecoded,
                    "F3D parameter frame matches no parameter grammar",
                ),
            )?);
        }
    }
    Ok(())
}

fn report_parameter_trailer_flags(
    report: &mut DecodeBody,
    flagged: &[crate::design::decode::parameters::StreamParameterCount],
) {
    for parameters in flagged {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterTrailerFlagUninterpreted,
            format_args!(
                "{} decoded parameter(s) in {} set an uninterpreted flag in the expression trailer.",
                parameters.count, parameters.stream
            ),
        );
    }
}

fn report_parameter_header_flags(
    report: &mut DecodeBody,
    flagged: &[crate::design::decode::parameters::StreamParameterCount],
) {
    for parameters in flagged {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterHeaderFlagUninterpreted,
            format_args!(
                "{} decoded parameter(s) in {} set the header flag at offset 21; the flag is not interpreted (f3d-open-items.md DR-1007).",
                parameters.count, parameters.stream
            ),
        );
    }
}

fn report_parameter_driven_flags(
    report: &mut DecodeBody,
    flagged: &[crate::design::decode::parameters::StreamParameterCount],
) {
    for parameters in flagged {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterDrivenFlagAssumed,
            format_args!(
                "{} decoded parameter(s) in {} set the second flag byte of the expression trailer, read as the driven flag (f3d-open-items.md DR-144).",
                parameters.count, parameters.stream
            ),
        );
    }
}

fn report_parameter_owner_trailer_flags(
    report: &mut DecodeBody,
    flagged: &[crate::design::decode::parameters::StreamParameterCount],
) {
    for owners in flagged {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterOwnerTrailerFlagUninterpreted,
            format_args!(
                "{} decoded parameter owner(s) in {} set the final byte of the compact trailer before the companion reference; the flag is not interpreted.",
                owners.count, owners.stream
            ),
        );
    }
}

fn report_parameter_null_owners(
    report: &mut DecodeBody,
    null_owners: &[crate::design::decode::parameters::StreamParameterCount],
) {
    for parameters in null_owners {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterOwnerUnstored,
            format_args!(
                "{} decoded parameter(s) in {} store the null owner in the compact null-owner form; they are read without an owner binding.",
                parameters.count, parameters.stream
            ),
        );
    }
}

fn report_unparsed_parameter_owners(report: &mut DecodeBody, count: usize) {
    if count != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ParameterOwnerUnparsed,
            format_args!(
                "{count} Design parameter owner binding(s) match no owner grammar; their parameters state an unresolved owner."
            ),
        );
    }
}

fn report_design_projection_gaps(
    report: &mut DecodeBody,
    native: &F3dNative,
    sketches: &crate::design::sketches::Sketches,
) -> Result<(), CodecError> {
    let gaps = design_projection_gaps(native, sketches)?;
    let history_budget_skips = native
        .asm_histories
        .iter()
        .filter(|history| history.binding_budget_exceeded)
        .count();
    if history_budget_skips != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::HistoryBindingBudgetExceeded,
            format_args!(
                "{history_budget_skips} ASM history stream(s) retain only their state headers, with no bulletin boards, history records or historical topology, because their estimated retained size exceeded the decode session's remaining retained-byte allowance."
            ),
        );
    }
    let recipe_search_skips = native
        .design_edge_operands
        .iter()
        .filter(|operand| operand.recipe_search_exhausted)
        .map(|_| 1_u64)
        .sum::<u64>()
        + native
            .design_face_operands
            .iter()
            .map(|operand| u64::from(operand.recipe_search_exhaustions))
            .sum::<u64>();
    for cap in crate::records::feature::patterns::RectangularPatternSearchCap::ALL {
        let capped_pattern_searches = native
            .design_parameter_scopes
            .iter()
            .filter_map(
                crate::records::feature::scope::DesignParameterScope::rectangular_pattern_construction,
            )
            .filter(|construction| construction.instance_search_cap() == Some(cap))
            .count();
        if capped_pattern_searches != 0 {
            push_loss_vec(
                &mut report.losses,
                F3dLossCode::FeaturePatternInstanceSearchCapped,
                format_args!(
                    "{capped_pattern_searches} rectangular pattern(s) have no instance transforms or direction because their instance search exceeded the local cap {} ({}).",
                    cap.name(),
                    cap.limit(),
                ),
            );
        }
    }
    if recipe_search_skips != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::RecipeSideSearchBudgetExceeded,
            format_args!(
                "{recipe_search_skips} Design recipe program(s) retain no recipe structure because their side-sequence search exceeded the local work cap RECIPE_SIDE_SEARCH_WORK ({}).",
                crate::design::decode::operands::recipe_structure::RECIPE_SIDE_SEARCH_WORK,
            ),
        );
    }
    for error in native
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::framing_errors)
    {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::HistoryRecordFramingFailed,
            format_args!(
                "An ASM history span remains opaque because record framing failed: {error}."
            ),
        );
    }
    if gaps.unresolved_body_bindings != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::DesignBodyBindingUnresolved,
            format_args!(
                "{} Design body-map pair(s) do not resolve to a body in the named BREP blob.",
                gaps.unresolved_body_bindings
            ),
        );
    }
    if gaps.history_only_body_bindings != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::HistoryOnlyBodyOmitted,
            format_args!(
                "{} Design body-map pair(s) name a body outside the current model: every Body container omits its entity and its browser node is hidden. The body stays in the named BREP blob and in the native body map, and does not reach `geometry.bodies`.",
                gaps.history_only_body_bindings
            ),
        );
    }

    if gaps.assumed_reference_image_flags != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::ReferenceImageFlagAssumed,
            format_args!(
                "{} Canvas image(s) store a zero flag byte before the second boundary segment; the decoder places each image by its boundary segments and payload frame and assumes that the byte leaves the placement unchanged (DR-308).",
                gaps.assumed_reference_image_flags
            ),
        );
    }

    if gaps.unrepaired_lost_edge_references != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::EdgeReferenceLostUnrepaired,
            format_args!(
                "{} source parametric edge reference(s) were marked EDGE_REFERENCE_LOST and have no independent complete selection proof.",
                gaps.unrepaired_lost_edge_references
            ),
        );
    }
    for scope in &native.design_parameter_scopes {
        if scope.kind() != crate::records::feature::scope::DesignFeatureKind::Emboss {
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
    let mut push = |code: F3dLossCode,
                    count: usize,
                    message: std::fmt::Arguments<'_>|
     -> Result<(), CodecError> {
        if count != 0 {
            push_loss_vec(&mut report.losses, code, message);
        }
        Ok(())
    };
    let mut uninterpreted_scopes = 0;
    for scope in &native.design_parameter_scopes {
        if scope.occurrence_transfer.is_none()
            && scope.occurrence_transfer_intent.is_none()
            && scope.captured_positions.is_none()
            && scope.payload().is_uninterpreted()
        {
            uninterpreted_scopes += 1;
        }
    }
    push(
        F3dLossCode::FeatureScopePayloadUninterpreted,
        uninterpreted_scopes,
        format_args!(
            "{uninterpreted_scopes} native feature scope(s) retain their source envelope without interpreted specialized operation data."
        ),
    )?;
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
        push(
            code,
            1,
            format_args!(
                "Reverse Normal scope {} with link {} takes no timeline position: {reason}.",
                unplaced.scope_id, unplaced.link
            ),
        )?;
    }
    for ordered in &gaps.record_ordered_linked_scopes {
        push(
            F3dLossCode::FeatureReverseNormalLinkOrderAssumed,
            1,
            format_args!(
                "Reverse Normal scope {} with link {} takes its timeline position by record order among the linked scopes of its timeline item.",
                ordered.scope_id, ordered.link
            ),
        )?;
    }
    push(
        F3dLossCode::ParameterOwnerUnrecognized,
        gaps.unresolved_parameter_owners,
        format_args!(
            "{} decoded Design parameter owner binding(s) have no recognized feature scope.",
            gaps.unresolved_parameter_owners
        ),
    )?;
    push(
        F3dLossCode::ParameterUnitUntyped,
        gaps.untyped_parameter_units,
        format_args!(
            "{} decoded Design parameter(s) retain unit tokens without a settled neutral quantity kind.",
            gaps.untyped_parameter_units
        ),
    )?;
    push(
        F3dLossCode::SketchRelationNativeRetained,
        gaps.native_sketch_relations,
        format_args!(
            "{} sketch relation(s) retain native operands because no unique neutral relation was resolved.",
            gaps.native_sketch_relations
        ),
    )?;
    push(
        F3dLossCode::SketchEqualEllipsesNative,
        gaps.native_equal_ellipses,
        format_args!(
            "{} sketch relation(s) with only the equal bit on two elliptical entities retain native operands because the neutral equal relation takes only lines and circular entities.",
            gaps.native_equal_ellipses
        ),
    )?;
    push(
        F3dLossCode::SketchEqualEllipsesNative,
        gaps.withheld_equal_ellipse_groups,
        format_args!(
            "{} dimension locus group(s) whose owner role names the equal constraint and no other constraint, and that hold an elliptical entity, take the relation of their loci and withhold the equal relation, because the neutral equal relation takes only lines and circular entities.",
            gaps.withheld_equal_ellipse_groups
        ),
    )?;
    push(
        F3dLossCode::SketchOffsetOneOperandAssumed,
        gaps.one_operand_offset_frames,
        format_args!(
            "{} offset dimension(s) come from a `Linear Dimension*` annotation frame with one curve operand and no null locus, read as the single-source offset form.",
            gaps.one_operand_offset_frames
        ),
    )?;
    push(
        F3dLossCode::SketchDimensionNativeRetained,
        gaps.native_dimensions,
        format_args!(
            "{} sketch dimension(s) retain native operands because no unique neutral dimension was resolved.",
            gaps.native_dimensions
        ),
    )?;
    push(
        F3dLossCode::SketchPlacementUnprojected,
        gaps.unprojected_sketch_placements,
        format_args!(
            "{} decoded Sketch placement(s) have no neutral sketch.",
            gaps.unprojected_sketch_placements
        ),
    )?;
    push(
        F3dLossCode::SketchPointUnprojected,
        gaps.unprojected_sketch_points,
        format_args!(
            "{} decoded sketch point(s) have no neutral sketch entity.",
            gaps.unprojected_sketch_points
        ),
    )?;
    push(
        F3dLossCode::SketchCurveUnprojected,
        gaps.unprojected_sketch_curves,
        format_args!(
            "{} decoded sketch curve(s) have no neutral sketch entity.",
            gaps.unprojected_sketch_curves
        ),
    )?;
    push(
        F3dLossCode::SketchSurfaceUnprojected,
        gaps.unprojected_sketch_surfaces,
        format_args!(
            "{} decoded sketch surface(s) have no neutral spatial sketch entity.",
            gaps.unprojected_sketch_surfaces
        ),
    )?;
    push(
        F3dLossCode::SketchTextUnprojected,
        gaps.unprojected_sketch_texts,
        format_args!(
            "{} decoded sketch text record(s) have no neutral sketch entity.",
            gaps.unprojected_sketch_texts
        ),
    )?;
    push(
        F3dLossCode::SketchTextStyleUnprojected,
        gaps.unprojected_sketch_text_styles,
        format_args!(
            "{} decoded sketch text record(s) retain unsupported style or orientation state.",
            gaps.unprojected_sketch_text_styles
        ),
    )?;
    push(
        F3dLossCode::SketchPatternStateUnprojected,
        gaps.unprojected_sketch_pattern_states,
        format_args!(
            "{} sketch pattern(s) retain unsupported symmetry, suppression or flag state.",
            gaps.unprojected_sketch_pattern_states
        ),
    )?;
    push(
        F3dLossCode::SketchGeometryFlagUnprojected,
        gaps.unprojected_sketch_flags,
        format_args!(
            "{} sketch Geometry member(s) set the byte-34 flag; the native sketch visibility keeps it as sketch_flag.",
            gaps.unprojected_sketch_flags
        ),
    )?;
    push(
        F3dLossCode::SketchRelationUnprojected,
        gaps.unprojected_sketch_relations,
        format_args!(
            "{} decoded sketch relation(s) have no neutral constraint.",
            gaps.unprojected_sketch_relations
        ),
    )?;
    push(
        F3dLossCode::DimensionUnprojected,
        gaps.unprojected_dimensions,
        format_args!(
            "{} Design dimension parameter(s) have no parameter-backed neutral or native sketch constraint.",
            gaps.unprojected_dimensions
        ),
    )?;
    Ok(())
}

fn model_brep_candidates<'s>(
    scan: &'s ContainerScan<'_>,
    blob_names: &[String],
) -> Result<Vec<&'s BrepFacts>, CodecError> {
    let mut candidates = Vec::new();
    for blob_name in blob_names {
        let mut matches = container::design_breps(scan)
            .filter(|brep| brep.name.rsplit('/').next() == Some(blob_name.as_str()));
        let Some(brep) = matches.next() else {
            if container::brep_entries(scan).any(|entry| {
                entry.name.rsplit('/').next() == Some(blob_name.as_str())
                    && entry.attributes.contains_key("payload_error")
            }) {
                continue;
            }
            return Err(CodecError::malformed(format_args!(
                "Design body map references missing BREP entry {blob_name}"
            )));
        };
        if matches.next().is_some() {
            return Err(CodecError::malformed(format_args!(
                "Design body map BREP basename is ambiguous: {blob_name}"
            )));
        }

        candidates.push(brep);
    }
    Ok(candidates)
}

/// Decode the document model from its text-encoded carriers.
///
/// The text encoding is the model carrier only when no binary stream decoded,
/// so the caller runs this after the binary candidate loop. Every `.sat` and
/// `.smt` entry that parses and produces geometry joins the merged graph;
/// with more than one contributing entry, each graph is qualified by its
/// entry basename.
fn try_decode_text_model(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<(BrepFacts, Brep)>, CodecError> {
    let mut parts: Vec<(BrepFacts, Brep)> = Vec::new();
    for name in container::text_brep_names(scan) {
        let bytes = scan.entry_bytes(name)?;
        let stream = match scan.text_breps.get(name) {
            Some(crate::container::TextBrepFraming::Parsed(stream)) => stream,
            Some(crate::container::TextBrepFraming::Unframed(error)) => {
                return Err(CodecError::malformed(format_args!(
                    "text BREP entry {name} failed to parse: {error}"
                )));
            }
            Some(crate::container::TextBrepFraming::Malformed(error)) => {
                return Err(CodecError::malformed(error));
            }
            Some(crate::container::TextBrepFraming::UnsupportedLength(error)) => {
                return Err(CodecError::NotImplemented(error.to_string()));
            }
            None => {
                return Err(CodecError::malformed(format_args!(
                    "text BREP entry {name} was not framed"
                )));
            }
        };
        let mut decoded = brep::decode_text(ctx, stream, bytes, name, crate::ids::ID_FORMAT)?;
        if decoded.asm.surfaces.is_empty()
            && decoded.asm.points.is_empty()
            && decoded.asm.faces.is_empty()
        {
            given_up.extend(decoded.give_up_withheld(ctx, scan, name, None)?);
            continue;
        }
        // Facts for the report and source attributes. The header carries the
        // stream's own unit; the decoded token values are already in the
        // centimetre convention.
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
                kernel: Some(crate::container::KernelFraming::Text {
                    header,
                    terminator: stream.terminator,
                }),
                sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(bytes),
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
            part.qualify_ids(ctx, crate::ids::ID_FORMAT, namespace)?;
        }
        match &mut merged {
            None => merged = Some((facts, part)),
            Some((_, whole)) => whole.append(part),
        }
    }
    Ok(merged)
}

/// Optional geometry index after a successful B-rep transfer.
///
/// Absence means the document is assembled from Design / mesh / presentation
/// content alone; product decoding still runs through the same session path.
struct GeometryIndex {
    primary_model_brep_name: String,
    annotation_records: Vec<cadmpeg_asm::brep::annotations::AnnotationRecord>,
}

/// Whether to omit source-image-backed native arenas on decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeCompact {
    /// Emit all decoded native arenas (used by the writer's baseline reader).
    Off,
    /// Standalone decode whose `FILE_SOURCE_IMAGE_ID` will be retained.
    Standalone,
    /// Archive-member decode whose `<key>@file:source-image#0` will be retained.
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

/// State shared by every finalization path for one decoded F3D member.
#[derive(Debug)]
struct DecodeSessionState {
    token: NativeToken,
    admitted_entities: u64,
    report_scope: crate::report::ReportScope,
    model_body_count: Option<usize>,
    model_selection_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Archive entries the model selection gave up.
    given_up: Vec<GivenUpPart>,
    native_compact: NativeCompact,
}

struct DeferredBodylessInputs {
    model_body_maps_empty: bool,
    model_body_maps_explicitly_empty: bool,
    has_appearance: bool,
    /// The losses of the occurrence appearances, which the report takes after
    /// [`reconcile_appearance_loss`].
    occurrence_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    mesh_projection: MeshProjection,
}

/// Geometry-path inputs carried from construction to product decoding.
struct GeometrySessionPath {
    index: GeometryIndex,
}

enum SessionPath {
    Geometry(Box<GeometrySessionPath>),
    Bodyless {
        mesh_projection: MeshProjection,
        model_body_maps_empty: bool,
        model_body_maps_explicitly_empty: bool,
    },
}

/// Store a bodyless design's records and attach its owners. The body history
/// tails collected for the design are reported here, as on the geometry path.
/// Returns the ASM history
/// of each parameter scope that binds one, by scope id.
fn store_bodyless_design(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    mut design: design_intent::DesignNative,
    native: &mut F3dNative,
    sketches: &crate::design::sketches::Sketches,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    (
        std::collections::HashMap<String, String>,
        Vec<crate::design::parameters::Parameter>,
    ),
    CodecError,
> {
    let tails = std::mem::take(&mut design.body_history_tails);
    let parameters = std::mem::take(&mut design.parameters);
    let scope_histories = std::mem::take(&mut design.scope_histories);
    let inactive_outputs = std::mem::take(&mut design.inactive_outputs);
    design.store(native);
    attach_design(
        ctx,
        scan,
        native,
        &crate::history::owners::AttachInputs {
            sketches,
            parameters: &parameters,
            scope_histories: &scope_histories,
            inactive_outputs: &inactive_outputs,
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

/// Bind the stored design's features and sketches to their product
/// definitions, then project the configuration tables from the features as
/// this pass leaves them, and with the output bodies the body history bound.
pub(crate) fn attach_design(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    native: &mut F3dNative,
    inputs: &crate::history::owners::AttachInputs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let producers = crate::design::stored_results::body_producers(native);
    crate::history::owners::attach(ctx, scan, native, inputs, ir, losses)?;
    crate::design::configurations::configure(native, &producers);
    Ok(())
}

/// Phase-2 outcome as product projection and finalization see it.
enum DesignState {
    /// Phase 2 ran. Its native records wait for finalization.
    Projected(Box<design_intent::DesignNative>),
    /// No phase-2 output: the request is below [`DecodeDepth::Design`], or
    /// phase 2 failed and the containment loss and a native
    /// [`crate::records::design_intent::DesignIntentFailure`] say so. The design reports read
    /// phase-2 records, so they do not run.
    Absent,
}

/// The inputs one decoded path hands to finalization.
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
    let count = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| {
            cadmpeg_asm::brep::emit::is_saved_free_edge_body(&body.id) && !owned.contains(&body.id)
        })
        .count();
    (count != 0).then(|| F3dLossCode::SavedFreeEdgeBodyUnowned.note(format!(
        "{count} saved free-edge bodies have no product-definition owner; their component placement is not assigned."
    )))
}

/// Whether a body-map pair of `bindings` or a `BodiesRoot` member of `members`
/// names a body that is not in the past of the design. A body that only
/// history-only pairs name has no body to place later.
fn names_current_body(
    bindings: &[crate::records::bodies::DesignBodyBinding],
    members: &[crate::records::bodies::DesignBodyMember],
) -> bool {
    let past = bindings
        .iter()
        .filter(|binding| binding.history_only)
        .map(|binding| {
            (
                crate::ids::native_stream(binding.id()),
                binding.entity_suffix,
            )
        })
        .collect::<std::collections::HashSet<_>>();
    bindings.iter().any(|binding| !binding.history_only)
        || members.iter().any(|member| {
            !past.contains(&(crate::ids::native_stream(member.id()), member.entity_suffix))
        })
}

impl FinalizePath {
    fn component_bodies(
        &self,
        bodies: &[cadmpeg_ir::topology::Body],
        has_pending_body_source: bool,
    ) -> Option<std::collections::BTreeSet<cadmpeg_ir::ids::BodyId>> {
        match self {
            Self::Geometry(_) => Some(
                bodies
                    .iter()
                    .filter(|body| !cadmpeg_asm::brep::emit::is_saved_free_edge_body(&body.id))
                    .map(|body| body.id.clone())
                    .collect(),
            ),
            Self::Bodyless(inputs) if inputs.model_body_maps_empty && !has_pending_body_source => {
                Some(std::collections::BTreeSet::new())
            }
            Self::Bodyless(_) => None,
        }
    }
}

/// Private decode accumulator for one `.f3d` document.
struct F3dDecodeSession<'a> {
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
    scan: &'a ContainerScan<'a>,
    native: F3dNative,
    ir: CadIr,
    source_attributes: std::collections::BTreeMap<String, String>,
    report: DecodeBody,
    report_scope: crate::report::ReportScope,
    unknowns: Vec<UnknownRecord>,
    /// Classes of the content the source image holds that no arena carries.
    untyped: std::collections::BTreeSet<cadmpeg_core::decode::ArenaClass>,
    admitted_entities: u64,
    /// The ASM history of each parameter scope that binds one, by scope id.
    scope_histories: std::collections::HashMap<String, String>,
    parameters: Vec<crate::design::parameters::Parameter>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    history_owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    sketches: crate::design::sketches::Sketches,
    tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    joints: Vec<ScopeJoint>,
    prefetched_material_assets: Option<materials::DecodedMaterialAssets>,
    prefetched_act: Option<Result<crate::act::DecodedAct, CodecError>>,
    native_compact: NativeCompact,
}

impl<'a> F3dDecodeSession<'a> {
    fn from_geometry(
        ctx: &'a DecodeContext<'a>,
        scan: &'a ContainerScan<'a>,
        primary_model_brep: &BrepFacts,
        brep: Brep,
        body_visibilities: Vec<crate::records::bodies::BodyVisibility>,
        undecoded_candidates: usize,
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
        let mut untyped = std::collections::BTreeSet::new();
        let stats = &brep.asm.stats;
        if undecoded_candidates != 0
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
        if undecoded_candidates != 0 {
            push_loss_vec(
                &mut report.losses,
                F3dLossCode::BrepBlobUndecoded,
                format_args!(
                    "{undecoded_candidates} Design-referenced BREP blob(s) could not be decoded."
                ),
            );
        }
        let design_body_bindings = crate::design::decode::body::decode_design_body_bindings(
            ctx,
            scan,
            Some(&primary_model_brep.name),
            &brep.asm.body_native_keys,
            &brep.ordinal_blobs,
        )?;
        let (prefetched_act, ir_res) = if cadmpeg_core::parallelism() > 1 {
            crate::scoped::join(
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
        // ASM transfer already charged its delta; keep the running counter in
        // sync so a later admit_entities call cannot double-count those bodies.
        let mut admitted_entities = u64_from_index(ir.entity_count());
        let AsmTransferRemainder {
            unknowns,
            stats: _,
            annotation_records,
            unbounded_faces: _,
            // Each BREP entry gave its withheld records up before the graphs
            // merged.
            withheld: _,
            undecoded_procedural_curve_edges: _,
            approximated_procedural_curve_edges: _,
        } = asm_remainder;
        let (subds, subd_losses) = crate::tsm::decode(ctx, scan, &mut given_up)?;
        // No v11 form states a `cage` yet (its forms are unresolved), so each
        // cage lies outside every form's `cage` and belongs to a body of its
        // own (§5.6). Interim: the source states no display name, colour, or
        // visibility for that body.
        for surface in subds {
            let key = surface.id.key();
            ir.geometry.push_cage_object(
                surface,
                cadmpeg_ir::ids::BodyId::compose(
                    &cadmpeg_ir::identity_namespace!("f3d", "tspline", "body"),
                    key.clone(),
                ),
                cadmpeg_ir::ids::RegionId::compose(
                    &cadmpeg_ir::identity_namespace!("f3d", "tspline", "region"),
                    key.clone(),
                ),
                cadmpeg_ir::ids::ShellId::compose(
                    &cadmpeg_ir::identity_namespace!("f3d", "tspline", "shell"),
                    key,
                ),
            );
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
                ir,
                source_attributes,
                report,
                report_scope,
                unknowns,
                untyped,
                admitted_entities,
                scope_histories: std::collections::HashMap::new(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                prefetched_material_assets: None,
                prefetched_act,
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
            container_losses(scan, brep_outcome),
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
                ir,
                source_attributes,
                report,
                report_scope,
                unknowns,
                untyped,
                admitted_entities,
                scope_histories: std::collections::HashMap::new(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                prefetched_material_assets: None,
                prefetched_act: None,
                native_compact,
            },
            SessionPath::Bodyless {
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

    /// Decode design graph, products, annotations, and the report.
    fn into_result(
        mut self,
        path: SessionPath,
        pending: Option<PendingBeside>,
    ) -> Result<AuthoredDecoded, CodecError> {
        self.admit_model_entities("admit F3D geometry entities")?;
        let mut prereqs = self.decode_product_prereqs(&path, pending)?;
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
        report_parameter_trailer_flags(&mut self.report, &prereqs.design_parameter_trailer_flags);
        report_parameter_driven_flags(&mut self.report, &prereqs.design_parameter_driven_flags);
        report_parameter_null_owners(&mut self.report, &prereqs.design_parameter_null_owners);
        report_parameter_header_flags(&mut self.report, &prereqs.design_parameter_header_flags);
        report_parameter_owner_trailer_flags(
            &mut self.report,
            &prereqs.design_parameter_owner_trailer_flags,
        );
        report_unparsed_parameter_owners(
            &mut self.report,
            prereqs.design_parameter_owner_unparsed.len(),
        );
        self.report
            .losses
            .extend(prereqs.design_superseded_scope_envelopes.losses());
        self.report
            .losses
            .extend(prereqs.design_component_occurrence_losses.iter().cloned());
        self.report.losses.extend(
            crate::design::decode::components::superseded_occurrences_loss(
                prereqs.design_superseded_component_occurrences,
            ),
        );
        self.report.losses.extend(
            crate::design::decode::components::ambiguous_current_poses_loss(
                prereqs.design_ambiguous_current_poses,
            ),
        );
        self.report.losses.extend(
            crate::design::decode::components::unbound_naming_spaces_loss(
                prereqs.design_unbound_component_naming_spaces,
            ),
        );
        let path = self.decode_products(path, &mut prereqs)?;
        let design = self.decode_design_state(&path, &prereqs)?;
        self.finalize(path, prereqs, design)
    }

    /// Run phase 2 and merge its outputs, or contain its failure.
    ///
    /// This is the one point that decides whether design intent enters the
    /// document. Phase 2 does not run when the phase-1 timelines did not
    /// decode, nor below [`DecodeDepth::Design`] where
    /// [`Self::cuts_design_intent`] holds; where it does not, phase 2 runs and
    /// the session delivers `Design`. [`DesignState::Absent`] leaves a complete
    /// product and geometry document from phase 1. A resource refusal, or any
    /// error after the session fused, still refuses the document.
    fn decode_design_state(
        &mut self,
        path: &FinalizePath,
        prereqs: &prereqs::ProductPrereqs,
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
        let (failure_cause, failure) = match &prereqs.design_feature_timelines {
            Ok(timelines) => match self.decode_design_intent(path, prereqs, timelines) {
                Ok(design) => {
                    return Ok(DesignState::Projected(Box::new(self.merge_design(design))));
                }
                Err(error)
                    if matches!(error, CodecError::ResourceLimit(_))
                        || self.ctx.resource_refusal().is_some() =>
                {
                    return Err(error);
                }
                Err(error) => charged(&error),
            },
            Err(error) => match self.ctx.resource_refusal() {
                Some(limit) => return Err(CodecError::ResourceLimit(limit)),
                None => charged(error),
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
            crate::records::design_intent::DesignIntentFailure {
                id: crate::ids::DESIGN_INTENT_FAILURE_ID.to_owned(),
                reason: failure,
            },
        );
        self.note_undecoded_design();
        Ok(DesignState::Absent)
    }

    /// Gives up for `cause` the sources phase 2 reads after it failed with
    /// `failure`: each Design stream and Design configuration entry as an
    /// archive entry, and the history partition of each history BREP that
    /// stores one, from where the history decode starts, each holding Design
    /// content.
    fn give_up_design_sources(&mut self, cause: Cause, failure: &str) -> Result<(), CodecError> {
        let error = || {
            crate::loss::give_up_error(
                cause,
                format_args!("design intent was not decoded: {failure}"),
            )
        };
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
            let bytes = scan.entry_bytes(&brep.name)?;
            let Some(start) =
                crate::history::partition_start(bytes).filter(|_| !brep.empty_history)
            else {
                continue;
            };
            self.given_up.push(scan.give_up_entry_span(
                self.ctx,
                &brep.name,
                design_intent::HISTORY_PART,
                start..bytes.len(),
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

    /// Note design content held in typed native envelopes whose payload the
    /// decoder did not interpret.
    fn note_uninterpreted_design(&mut self) {
        if self
            .native
            .design_parameter_scopes
            .iter()
            .any(|scope| scope.payload().is_uninterpreted())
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

    /// Whether a decode below full depth can stop before phase 2 and still
    /// agree with the full decode on every model arena.
    ///
    /// Phase 2 projects Canvas and Decal images into model assets; a decode
    /// that stops reads those images alone from the phase-1 scopes. A bodyless
    /// document without a mesh, BREP stream, or declared body that is not an
    /// assembly classifies itself by the sketch entities and canvas images
    /// phase 2 projects. An assembly classifies itself by its external
    /// references alone. An F3Z member whose archive delivers design decodes
    /// its design.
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
        crate::xref::is_assembly(
            self.ctx,
            self.scan,
            prereqs.xref_table(),
            inputs.model_body_maps_empty,
        )
    }

    /// Add the Canvas and Decal image assets that phase 2 projects into the
    /// model to a decode that stops before phase 2. Where phase 2 would have
    /// failed to read them, design intent holds them as undecoded Design
    /// content, and the model keeps no image.
    fn project_scope_images(
        &mut self,
        prereqs: &prereqs::ProductPrereqs,
    ) -> Result<(), CodecError> {
        let Ok(timelines) = &prereqs.design_feature_timelines else {
            return Ok(());
        };
        match design_intent::decode_scope_images(
            self.ctx,
            self.scan,
            prereqs,
            timelines,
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
            Err(error)
                if matches!(error, CodecError::ResourceLimit(_))
                    || self.ctx.resource_refusal().is_some() =>
            {
                Err(error)
            }
            Err(_) => Ok(()),
        }
    }

    /// Phase 1: take the geometry body bindings and decode the other product
    /// prerequisites.
    fn decode_product_prereqs(
        &mut self,
        path: &SessionPath,
        pending: Option<PendingBeside>,
    ) -> Result<prereqs::ProductPrereqs, CodecError> {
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
        } = match pending {
            Some(PendingBeside::Direct(fork)) if self.ctx.commit_fork(&fork) => fork.value,
            Some(PendingBeside::Trace(beside, trace)) if self.ctx.accept_trace(&trace) => beside,
            Some(PendingBeside::Single(fork)) if self.ctx.commit_fork(&fork) => match fork.value {
                SingleBrepSlot::Beside(beside) => beside,
                SingleBrepSlot::Stream(_) => decode_beside(self.ctx, self.scan, mode)?,
            },
            _ => decode_beside(self.ctx, self.scan, mode)?,
        };
        self.prefetched_material_assets = Some(material_assets);
        prereqs.history_retained_allowance = allowance;
        prereqs.design_body_bindings = design_body_bindings;
        self.given_up.append(&mut prereqs.given_up);
        Ok(prereqs)
    }

    /// Phase 2: decode design intent over the prerequisites and the geometry.
    fn decode_design_intent(
        &self,
        path: &FinalizePath,
        prereqs: &prereqs::ProductPrereqs,
        timelines: &[crate::records::entity_header::DesignFeatureTimeline],
    ) -> Result<design_intent::DesignOutputs, CodecError> {
        let model = &self.ir.model;
        let geometry = &self.ir.geometry;
        if self.ctx.depth() == DecodeDepth::Design && !self.ctx.wants(Product::ModelingHistory) {
            return design_intent::decode_non_history_design_intent(
                self.ctx,
                self.scan,
                prereqs,
                timelines,
                &model.assets,
            );
        }
        let outputs = design_intent::decode(&design_intent::DesignInputs {
            ctx: self.ctx,
            scan: self.scan,
            prereqs,
            timelines,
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
                path: match path {
                    FinalizePath::Geometry(_) => design_intent::DesignPath::Geometry,
                    FinalizePath::Bodyless(_) => design_intent::DesignPath::Bodyless,
                },
            },
        })?;
        // A record-level recovery turns every other error into a loss. A
        // resource refusal that one of them swallowed still ends the session.
        if let Some(limit) = self.ctx.resource_refusal() {
            return Err(limit.into());
        }
        Ok(outputs)
    }

    /// Add the phase-2 losses and assets. Native records wait for
    /// finalization, after the product prerequisites.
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
    ) -> Result<FinalizePath, CodecError> {
        let scan = self.scan;
        let act = match self.prefetched_act.take() {
            Some(result) => result?,
            None => crate::act::decode(scan)?,
        };
        self.native.act_entities = act.entities;
        self.native.act_guids = act.guids;
        self.native.act_registry_channels = act.registry_channels;
        self.native.act_component_links = act.component_links;
        self.native.act_table_references = act.table_references;

        let occurrence_appearances;
        let mut finalize_path = match path {
            SessionPath::Geometry(geometry_path) => {
                let GeometrySessionPath { index } = *geometry_path;
                let material_assets = match self.prefetched_material_assets.take() {
                    Some(assets) => assets,
                    None => materials::decode_assets(self.ctx, scan)?,
                };
                let materials = materials::bind_with_body_bindings(
                    self.ctx,
                    scan,
                    material_assets,
                    &prereqs.design_material_assignments,
                    &prereqs.design_body_bindings,
                )?;
                if materials.untyped_distance_properties != 0 {
                    self.untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
                }
                report_untyped_material_distances(
                    &mut self.report,
                    materials.untyped_distance_properties,
                );
                self.given_up.extend(materials.given_up);
                occurrence_appearances = materials.occurrence_appearances;
                self.ir.model.appearances = materials.appearances;
                self.ir.model.appearance_bindings = materials.bindings;
                self.ir.model.physical_materials = materials.physical_materials;
                self.ir.model.mass_properties = materials.mass_properties;
                let face_losses =
                    resolve_face_appearance_bindings(&mut self.ir, &materials.face_assignments)?;
                apply_appearance_base_colors(&mut self.ir);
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
                );
                self.report.losses.extend(materials.losses);
                self.report.losses.extend(face_losses);
                self.report.losses.extend(unread_face_appearance_loss(
                    &self.ir,
                    &materials.unread_faces,
                ));
                self.report.losses.extend(name_losses);
                annotate_docstruct(self.ctx, &mut self.source_attributes, scan)?;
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
                mesh_projection,
                model_body_maps_empty,
                model_body_maps_explicitly_empty,
            } => {
                let decoded_materials = match self.prefetched_material_assets.take() {
                    Some(assets) => materials::bind_with_body_bindings(
                        self.ctx,
                        scan,
                        assets,
                        &prereqs.design_material_assignments,
                        &[],
                    )?,
                    None => materials::decode(self.ctx, scan)?,
                };
                if decoded_materials.untyped_distance_properties != 0 {
                    self.untyped.insert(cadmpeg_core::decode::ArenaClass::Model);
                }
                report_untyped_material_distances(
                    &mut self.report,
                    decoded_materials.untyped_distance_properties,
                );
                self.given_up.extend(decoded_materials.given_up);
                occurrence_appearances = decoded_materials.occurrence_appearances;
                self.ir.model.appearances = decoded_materials.appearances;
                self.ir.model.appearance_bindings = decoded_materials.bindings;
                self.ir.model.physical_materials = decoded_materials.physical_materials;
                self.ir.model.mass_properties = decoded_materials.mass_properties;
                self.report.losses.extend(decoded_materials.losses);
                annotate_docstruct(self.ctx, &mut self.source_attributes, scan)?;
                if let Some(table) = prereqs.xref_table() {
                    report_xref_placement_failures(&mut self.report, table);
                    report_xref_placement_overrides(&mut self.report, table);
                }
                FinalizePath::Bodyless(DeferredBodylessInputs {
                    model_body_maps_empty,
                    model_body_maps_explicitly_empty,
                    has_appearance: decoded_materials.has_topology_assignments,
                    occurrence_losses: Vec::new(),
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
        crate::design::components::paths::mark_superseded(
            &mut prereqs.design_component_occurrences,
            &prereqs.design_component_paths,
            &local_components,
        );
        let bodies = finalize_path.component_bodies(
            &self.ir.geometry.bodies,
            names_current_body(&prereqs.design_body_bindings, &prereqs.design_body_members)
                || container::text_brep_names(scan).next().is_some(),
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
            );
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
        if let Some(table) = prereqs.xref_table() {
            for failure in crate::xref_compose::own_path::unreached_placements(
                &self.ir.model,
                table,
                &prereqs.design_component_occurrences,
            )? {
                report_unstated_pose(&mut self.report, table, failure);
            }
        }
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
        let unresolved_links = self
            .native
            .act_component_links
            .iter()
            .filter(|link| {
                !act_roles::resolved(
                    link.stream(),
                    link.references.tracked_entity,
                    &local_components,
                    &prereqs.design_component_occurrences,
                    has_assembly,
                )
            })
            .count();
        if unresolved_links != 0 {
            push_loss_vec(
                &mut self.report.losses,
                F3dLossCode::ActComponentLinkUnresolved,
                format_args!(
                    "{unresolved_links} ACT component link(s) were retained natively without a resolved product-structure role."
                ),
            );
        }

        crate::xref_compose::state_file_identity(
            &mut self.ir.model,
            prereqs.xref_table(),
            self.scan.manifest_lineage_urn.as_deref(),
        );
        let parents = crate::tree::parent_ids(
            &self.ir.model.product_definitions,
            &self.ir.model.occurrences,
        );
        let native_visibility = crate::design::decode::hidden_occurrences::apply_hidden_occurrences(
            &mut self.ir.model.occurrences,
            &parents,
            &prereqs.design_component_occurrences,
            prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            &prereqs.design_hidden_occurrences,
            &local_components,
        );
        if native_visibility != 0 {
            self.report.losses.push(F3dLossCode::OccurrenceVisibilityNative.note(format!(
                "{native_visibility} hidden occurrence path(s) retain unbound carriers in native records; admitted occurrence visibility is projected."
            )));
        }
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
            materials::occurrences::MAX_BOUND_INSTANCES,
        );
        match &mut finalize_path {
            FinalizePath::Geometry(_) => self.report.losses.extend(unstated.losses()),
            FinalizePath::Bodyless(inputs) => inputs.occurrence_losses = unstated.losses(),
        }
        self.report.losses.extend(local.losses);
        // The opacity of a body fades its final colour.
        if matches!(finalize_path, FinalizePath::Geometry(_)) {
            self.report.losses.extend(apply_body_opacities(
                &mut self.ir,
                &self.native.body_visibilities,
            ));
        }
        let mut component_inserts = crate::design::components::ComponentInserts::decide(
            &prereqs.design_parameter_scopes,
            prereqs.feature_timelines().unwrap_or_default(),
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
        if geometry_only(self.ctx, self.scan, &self.report_scope) {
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
        crate::design::assembly::separate_joint::withhold_unprojected(
            &mut prereqs.design_parameter_scopes,
            &occurrence_paths,
        );
        let mut joints = crate::design::assembly::project_assembly_joints_with_paths(
            &prereqs.design_parameter_scopes,
            &prereqs.design_component_occurrences,
            &component_inserts,
            &prereqs.design_joint_motions,
            &occurrence_paths,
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
                        unresolved_dimension_companion_count(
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
                    let inactive_outputs = std::mem::take(&mut design.inactive_outputs);
                    let roots_unbound = design.configuration_roots_unbound;
                    design.store(&mut self.native);
                    attach_design(
                        ctx,
                        scan,
                        &mut self.native,
                        &crate::history::owners::AttachInputs {
                            sketches: &self.sketches,
                            parameters: &self.parameters,
                            scope_histories: &self.scope_histories,
                            inactive_outputs: &inactive_outputs,
                            history_owners: &self.history_owners,
                        },
                        &mut self.ir,
                        &mut self.report.losses,
                    )?;
                    report_unresolved_configuration_rules(
                        &mut self.report,
                        &self.native.design_configurations,
                        roots_unbound,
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
                        )?;
                    }
                }
                Some(index)
            }
            FinalizePath::Bodyless(inputs) => {
                let unresolved_companions = match &design {
                    _ if !history => 0,
                    DesignState::Projected(design) => unresolved_dimension_companion_count(
                        &DimensionCompanionSources::new(&prereqs, design),
                        &self.sketches,
                    ),
                    DesignState::Absent => 0,
                };
                let xref = prereqs.store(&mut self.native);
                let projected = match design {
                    DesignState::Projected(design) => {
                        let roots_unbound = design.configuration_roots_unbound;
                        (self.scope_histories, self.parameters) = store_bodyless_design(
                            ctx,
                            scan,
                            *design,
                            &mut self.native,
                            &self.sketches,
                            &mut self.ir,
                            &mut self.report.losses,
                        )?;
                        report_unresolved_configuration_rules(
                            &mut self.report,
                            &self.native.design_configurations,
                            roots_unbound,
                        );
                        true
                    }
                    DesignState::Absent => false,
                };
                reconcile_appearance_loss(&mut self.report, &self.ir, inputs.has_appearance);
                self.report.losses.extend(inputs.occurrence_losses);
                let mesh_projection = inputs.mesh_projection;
                if projected && history {
                    report_design_projection_gaps(&mut self.report, &self.native, &self.sketches)?;
                }
                ctx.admit_entities(
                    u64_from_index(self.ir.entity_count()),
                    &mut self.admitted_entities,
                    "admit F3D entities",
                )?;
                let assembly = match &xref {
                    Ok(Some(table)) => apply_assembly_classification(
                        self.ctx,
                        &mut self.report,
                        scan,
                        table,
                        inputs.model_body_maps_empty,
                    )?,
                    Ok(None) | Err(_) => false,
                };
                let brep_streams = container::design_breps(scan).count();
                let holds_past_bodies_only = !self.native.design_body_bindings.is_empty()
                    && !names_current_body(
                        &self.native.design_body_bindings,
                        &self.native.design_body_members,
                    );
                apply_carrier_classification(
                    &mut self.report,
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
                        declared_bodies: self.native.design_body_bindings.len()
                            + if inputs.model_body_maps_explicitly_empty {
                                0
                            } else {
                                self.native.design_body_members.len()
                            },
                        sketch_entities: self.sketches.entities.len()
                            + self.sketches.spatial_entities.len(),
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
                    assembly,
                );
                report_unresolved_dimension_companions(&mut self.report, unresolved_companions);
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
            ctx.admit_entities(
                u64_from_index(self.ir.entity_count() + self.joints.len()),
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
            let (stored, annotations) = crate::scoped::scope(|scope| {
                let ir = &self.ir;
                let sketches = &self.sketches;
                let native = &self.native;
                let unknowns = &self.unknowns;
                let handle = scope.spawn(move || {
                    populate_annotations_owned(
                        ir,
                        sketches,
                        scan,
                        native,
                        brep_records,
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
                sketches: self.sketches,
                tail_nodes: self.tail_nodes,
                joints: self.joints,
                records: self.native.into(),
                native_compact: self.native_compact,
            },
            &mut admitted_entities,
        )
    }
}

pub(crate) struct StandalonePrepared<'a> {
    decoded: AuthoredDecoded,
    body_tails: ProjectionTails,
    histories: Result<crate::design_v11::states::HistoryBreps<'a>, CodecError>,
}

pub(crate) fn start_standalone<'h>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
    buffers: &mut container::ProjectionBuffers<'_, 'h>,
) -> Result<StandalonePrepared<'h>, CodecError> {
    let mut decoded = standalone(
        std::mem::take(&mut buffers.solved),
        ctx,
        token,
        scan,
        NativeCompact::Standalone,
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
    Ok(StandalonePrepared {
        decoded,
        body_tails,
        histories,
    })
}

pub(crate) fn finish_standalone(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    source_image: &[u8],
    prepared: StandalonePrepared<'_>,
) -> Result<Decoded, CodecError> {
    let StandalonePrepared {
        decoded,
        body_tails,
        histories,
    } = prepared;
    let mut decoded = project_document(
        ctx,
        token,
        decoded,
        body_tails,
        crate::design_v11::states::HistorySource::Standalone(&histories),
        Some(compact_root_source_backed_for_states),
    )?;
    drop(histories);
    decoded.clear_projection_inputs();
    if ctx.wants_native("f3d")
        || ctx.wants(Product::ModelingHistory)
        || ctx.wants(Product::StoredStates)
    {
        decoded.retain_image(source_image)?;
    }
    compact_source_backed_native(token, &mut decoded.ir, &mut decoded.source_fidelity);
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
    let mut decoded = project_document(
        ctx,
        token,
        decoded,
        body_tails,
        crate::design_v11::states::HistorySource::Member(scan),
        None,
    )?;
    decoded.retain_image(scan.source_image)?;
    Ok(decoded.into_decoded())
}

fn standalone(
    solved: std::collections::BTreeMap<String, Box<[u8]>>,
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
    decoded.records.component_paths = Vec::new();
    let operations = crate::xref_compose::operation_pose::project_protected(
        ctx,
        token,
        &mut decoded.ir,
        &poses,
        &std::collections::BTreeSet::new(),
        &mut decoded.body.losses,
    )?;
    crate::xref_compose::own_path::place_with_rigid_groups(
        ctx,
        token,
        &mut decoded.ir,
        &decoded.joints,
        operations,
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
    pre_compact: Option<PreCompactHook>,
) -> Result<AuthoredDecoded, CodecError> {
    let depth = decoded.body.transfer.depth();
    let mut projected = crate::design_v11::Projected::default();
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
    cadmpeg_ir::design::projection::project_layer(
        ctx,
        "f3d",
        &mut decoded.ir,
        &mut decoded.body.losses,
        |ir, losses| {
            projected = crate::design_v11::project(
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
                    pre_compact,
                    pre_compact_annotations: pre_compact.is_some().then_some(&mut annotations),
                    ..Default::default()
                },
                losses,
            )?;
            Ok(())
        },
    )?;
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
    )?;
    release_projection_inputs(ctx, token, &mut decoded.ir);
    decoded.ir.finalize();
    Ok(decoded)
}

/// Decode one already-scanned F3Z member under archive-owned identity. With
/// `design`, the member decodes its design intent at every depth.
pub(crate) fn decode_archive_member<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    scan: &'a ContainerScan<'a>,
    dialects: &cadmpeg_core::dialect::DialectLayers,
    design: bool,
    native_compact: NativeCompact,
) -> Result<AuthoredDecoded, CodecError> {
    let mut decoded = decode_scanned_document(
        ctx,
        token,
        scan,
        crate::report::ReportScope::ArchiveMember {
            layers: dialects.clone(),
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
    decoded.retain_image(scan.source_image)?;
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
    solved: std::collections::BTreeMap<String, Box<[u8]>>,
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
        annotate_docstruct(ctx, &mut source_attributes, scan)?;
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
            container_losses(scan, &ModelBrepOutcome::NotAttempted),
        )?;
        let mut given_up = Vec::new();
        let mut unread = Vec::new();
        match crate::xref::decode(ctx, scan, &mut unread) {
            Ok(Some(table)) => {
                apply_assembly_classification(ctx, &mut report, scan, &table, false)?;
            }
            Ok(None) => {}
            Err(crate::xref::XrefFailure {
                error: error @ (CodecError::ResourceLimit(_) | CodecError::NotImplemented(_)),
                ..
            }) => {
                return Err(error);
            }
            Err(failure) => given_up.extend(failure.give_up(ctx, scan)?),
        }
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
                scope_histories: std::collections::HashMap::new(),
                parameters: Vec::new(),
                history_owners: std::collections::HashMap::new(),
                sketches: crate::design::sketches::Sketches::default(),
                tail_nodes: None,
                joints: Vec::new(),
                records: crate::design_v11::records::Records::default(),
                native_compact,
            },
            &mut admitted_entities,
        );
    }

    let (model_selection, unbound_body_bindings, all_body_visibility) =
        if cadmpeg_core::parallelism() > 1 {
            let (fused, vis) = crate::scoped::scope(|scope| {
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
    let model_breps = model_brep_candidates(scan, &model_selection.blob_names)?;
    let only_history_bodies = !unbound_body_bindings.is_empty()
        && unbound_body_bindings
            .iter()
            .all(|binding| binding.history_only);
    let mut brep_outcome = if model_selection.explicitly_empty {
        ModelBrepOutcome::ExplicitlyEmpty
    } else {
        ModelBrepOutcome::NotAttempted
    };

    // Every Design body-map pair names its owning BREP blob. Decode the
    // complete referenced set; a document-level model is not confined to one
    // arbitrary `.smbh` entry.
    let mut brep_given_up = Vec::new();
    if !model_breps.is_empty() {
        let mut primary_model_brep = None;
        let mut primary_kernel: Option<crate::container::KernelFraming> = None;
        let qualify_ids = model_selection.blob_names.len() > 1;
        let mut brep = Brep::default();
        let mut body_visibilities = Vec::new();
        let mut decoded_brep_count = 0usize;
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
                        reserve_additional_brep_capacities(&mut brep, &totals);
                    }
                }
                for (&candidate, stream) in wave_breps.iter().zip(streams) {
                    let stream = stream?;
                    brep_given_up.extend(stream.given_up);
                    if matches!(stream.outcome, ModelBrepOutcome::Failed { .. })
                        || !matches!(brep_outcome, ModelBrepOutcome::Failed { .. })
                    {
                        brep_outcome = stream.outcome;
                    }
                    if let Some(part) = stream.part {
                        if decoded_brep_count == 1 {
                            if let Some(totals) = total_capacities.take() {
                                reserve_remaining_brep_capacities(&mut brep, &totals);
                            }
                        }
                        if primary_model_brep.is_none() {
                            primary_model_brep = Some(candidate);
                            primary_kernel = stream.resolved_kernel;
                        }
                        body_visibilities.extend(stream.visibilities);
                        brep.append(part);
                        decoded_brep_count += 1;
                    }
                }
                Ok(())
            },
        )?;
        drop(selected);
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
                model_breps.len() - decoded_brep_count,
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

    // No binary stream decoded: the model may be carried only in the text
    // encoding.
    if let Some((text_facts, text_brep)) = try_decode_text_model(ctx, scan, &mut brep_given_up)? {
        let (session, path) = F3dDecodeSession::from_geometry(
            ctx,
            scan,
            &text_facts,
            text_brep,
            Vec::new(),
            0,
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

    // Keep the selected physical carrier outcome through metadata projection.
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

/// Projected mesh geometry and the Design records that own it.
struct MeshProjection {
    /// Number of projected mesh bodies, from containers and Design streams.
    count: usize,
    /// Number of decoded mesh geometry containers that no Design mesh body joins.
    unjoined: usize,
}

fn extend_unique_assets(
    assets: &mut Vec<cadmpeg_ir::assets::Asset>,
    incoming: Vec<cadmpeg_ir::assets::Asset>,
) -> Result<(), CodecError> {
    for asset in incoming {
        match assets.iter().find(|existing| existing.id == asset.id) {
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

/// Collects one mesh container outcome. A container that failed to decode
/// goes to `failed` for the caller to give up as an archive entry.
fn collect_mesh_outcome(
    bodies: &mut Vec<crate::design::decode::mesh::MeshBody>,
    report: &mut DecodeBody,
    failed: &mut Vec<(String, CodecError)>,
    outcome: crate::design::decode::mesh::MeshContainerOutcome,
) -> Result<(), CodecError> {
    use crate::design::decode::mesh::MeshContainerOutcome;
    match outcome {
        MeshContainerOutcome::Joined(body) => {
            bodies.push(body);
        }
        MeshContainerOutcome::Unjoined { entry_name } => push_loss_vec(
            &mut report.losses,
            F3dLossCode::MeshContainerUnjoined,
            format_args!(
                "mesh geometry container `{entry_name}` decoded but has no complete Design body join"
            ),
        ),
        MeshContainerOutcome::Failed {
            error: error @ CodecError::ResourceLimit(_),
            ..
        } => return Err(error),
        MeshContainerOutcome::Failed { entry_name, error } => {
            failed.push((entry_name, error));
        }
        MeshContainerOutcome::Unplaced {
            error: error @ CodecError::ResourceLimit(_),
            ..
        } => return Err(error),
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

/// Embed the archive entry of one mesh texture file as a neutral asset.
fn mesh_texture_asset(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    file: &crate::records::mesh::DesignMeshTextureFile,
    asset: &cadmpeg_ir::assets::AssetId,
) -> Result<cadmpeg_ir::assets::Asset, CodecError> {
    let media_type = std::path::Path::new(file.filename())
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(|extension| {
            if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
                Some("image/jpeg")
            } else if extension.eq_ignore_ascii_case("png") {
                Some("image/png")
            } else {
                None
            }
        })
        .map(str::to_owned);
    let bytes = scan.entry_bytes(file.archive_entry_name())?;
    // The asset keeps a decoded copy of the source texture bytes.
    ctx.retain_bytes(u64_from_index(bytes.len()), "retain F3D mesh texture bytes")?;
    cadmpeg_ir::assets::Asset::try_new(
        asset.clone(),
        Some(file.filename().to_owned()),
        media_type,
        cadmpeg_ir::assets::AssetContent::Embedded {
            data: cadmpeg_ir::assets::AssetData::new(bytes.to_vec())
                .ok_or_else(|| CodecError::Malformed("asset data must not be empty".into()))?,
        },
        None,
    )
    .map_err(CodecError::Malformed)
}

/// The meshes that `Mesh` scopes store in the Design streams, each a triangle
/// list of the document root. Returns their number.
fn project_inline_meshes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    native: &mut F3dNative,
    report: &mut DecodeBody,
) -> Result<usize, CodecError> {
    let meshes = match crate::design::decode::inline_mesh::decode_inline_meshes(ctx, scan) {
        Ok(meshes) => meshes,
        Err(CodecError::ResourceLimit(e)) => return Err(CodecError::ResourceLimit(e)),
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
            cadmpeg_ir::tessellation::TessellationId::mint(record.tessellation_id.clone())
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

/// Project each mesh body's container geometry into the tessellation arena.
///
/// A mesh body carries no B-rep topology: its geometry is a triangle list, and
/// the neutral tessellation arena is where a standalone triangle list belongs.
/// Returns the number of bodies projected and reports every mesh-geometry
/// container that no body claimed.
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
        Err(CodecError::ResourceLimit(e)) => return Err(CodecError::ResourceLimit(e)),
        Err(e) => {
            let before = given_up.len();
            let cause = Cause::Undecoded.of(&e);
            for entry in crate::container::paramesh_entries(scan) {
                given_up.extend(scan.give_up_entry(
                    ctx,
                    &entry.name,
                    cause,
                    crate::loss::give_up_error(
                        cause,
                        format_args!("F3D mesh bodies could not be decoded: {e}"),
                    ),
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
        .extend(crate::design::decode::mesh::mesh_guid_byte_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_component_flag_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_operation_record_losses(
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
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_wrapper_tail_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_owner_frame_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_body_frame_losses(
            &native.design_mesh_features,
        ));
    report
        .losses
        .extend(crate::design::decode::mesh::mesh_scope_prefix_losses(
            &native.design_mesh_features,
        ));
    let mut texture_assets = Vec::new();
    for texture in native
        .design_mesh_features
        .iter()
        .flat_map(|feature| feature.texture_table.resources())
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
        texture_assets.push(mesh_texture_asset(
            ctx,
            scan,
            &texture.file,
            &texture.asset,
        )?);
    }
    extend_unique_assets(&mut ir.model.assets, texture_assets)?;
    let mut texture_tables = std::collections::HashMap::new();
    for feature in &native.design_mesh_features {
        let mut texture_table = Vec::new();
        for texture in feature.texture_table.resources_in_flags_order() {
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
    let mut unresolved = std::collections::BTreeMap::new();
    // A container that no body names can hold the mesh of a listed body whose
    // records do not join, so it then counts as untransferred.
    let projection = MeshProjection {
        count: bodies.len() + inline,
        unjoined: if decoded.joined { unjoined } else { 0 },
    };
    for mut body in bodies {
        let texture_table = texture_tables.remove(&body.id).ok_or_else(|| {
            CodecError::Malformed("F3D joined mesh body has no owning texture table".into())
        })?;
        let texture_assignments = mesh_texture_assignments(
            ctx,
            body.texture_ids.as_deref(),
            &texture_table,
            body.triangles.len(),
        )?;
        let mut triangle_groups = Vec::new();
        for group in std::mem::take(&mut body.triangle_groups) {
            triangle_groups.push(cadmpeg_ir::tessellation::TessellationTriangleGroup::new(
                Some(group.source_id),
                group.triangles,
            ));
        }
        let channels = mesh_attribute_channels(
            &body.attributes,
            body.vertices.len(),
            &body.triangles,
            &mut unresolved,
        )?;
        // The paramesh registry states an unshaded mesh by carrying no
        // corner-normal channel, so the lane arrives absent, never empty.
        let corner_normals = match body.corner_normals.take() {
            Some(normals) => {
                let mut converted = Vec::new();
                for normal in normals {
                    converted.push(cadmpeg_ir::units::FiniteVector3::from(normal));
                }
                Some(converted)
            }
            None => None,
        };
        let mesh = cadmpeg_ir::tessellation::TessellationMesh::from_corner_lanes(
            body.vertices,
            body.triangles,
            corner_normals,
        )
        .map_err(|error| {
            CodecError::malformed(format_args!("paramesh body record {}: {error}", body.id))
        })?;
        let tessellation = cadmpeg_ir::tessellation::Tessellation::from_parts(
            cadmpeg_ir::tessellation::TessellationId::mint(body.id)
                .map_err(|error| CodecError::Malformed(error.to_string()))?,
            mesh,
            channels,
        )
        .map_err(|err| CodecError::Malformed(err.to_string()))?
        .with_feature_edges(body.feature_edges)
        .and_then(|mesh| mesh.with_triangle_groups(triangle_groups))
        .and_then(|mesh| mesh.with_texture_assignments(texture_assignments))
        .map_err(|err| CodecError::Malformed(err.to_string()))?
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

/// Resolve one-based `tid` values through a Design texture table. Zero leaves
/// the triangle untextured.
fn mesh_texture_assignments(
    ctx: &DecodeContext<'_>,
    texture_ids: Option<&[u32]>,
    textures: &[(String, cadmpeg_ir::assets::AssetId)],
    triangle_count: usize,
) -> Result<Vec<cadmpeg_ir::tessellation::TessellationTextureAssignment>, CodecError> {
    let Some(texture_ids) = texture_ids else {
        return Ok(Vec::new());
    };
    if texture_ids.len() != triangle_count {
        return Err(CodecError::Malformed(
            "F3D mesh texture-id count differs from the triangle count".into(),
        ));
    }
    let mut triangles =
        ctx.alloc_filled(textures.len(), Vec::new(), "f3d mesh texture assignments")?;
    for (triangle, texture_id) in texture_ids.iter().enumerate() {
        if *texture_id == 0 {
            continue;
        }
        let index = texture_id
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < textures.len())
            .ok_or_else(|| {
                CodecError::Malformed(
                    "F3D mesh triangle texture id names no Design texture resource".into(),
                )
            })?;

        triangles[index].push(u32::try_from(triangle).map_err(|_| {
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
            texture,
            triangles,
        });
    }
    Ok(assignments)
}

/// The channel's codec-qualified kind: the registry role and element code.
///
/// The element code is the layout of the bytes, not a flag word, so it is
/// part of the kind.
fn mesh_attribute_kind(
    attribute: &crate::paramesh::MeshAttribute,
) -> Option<cadmpeg_ir::design::names::CodecName> {
    cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::codec_id!("f3d"),
        &format!(
            "role-{}-element-{}",
            attribute.role,
            attribute.element_code()
        ),
    )
}

/// Project channels with a settled element layout and count unresolved channels
/// by domain.
///
/// An indexed channel stores one default value per vertex followed by values
/// selected at the explicit corner positions in its index stream. The IR keeps
/// the value table and expands those selections into one selector per triangle
/// corner.
fn mesh_attribute_channels(
    attributes: &[crate::paramesh::MeshAttribute],
    vertices: usize,
    triangles: &[[u32; 3]],
    unresolved: &mut std::collections::BTreeMap<crate::paramesh::MeshAttributeDomain, usize>,
) -> Result<Vec<cadmpeg_ir::tessellation::TessellationChannel>, CodecError> {
    use crate::paramesh::MeshAttributeDomain;

    let mut channels = Vec::new();
    for attribute in attributes {
        let Some(kind) = mesh_attribute_kind(attribute) else {
            *unresolved.entry(attribute.addressing.domain()).or_default() += 1;
            continue;
        };
        match (
            attribute.addressing.domain(),
            attribute.item_size(),
            attribute.count(),
        ) {
            (MeshAttributeDomain::Vertex, Some(item_size), Some(_)) => {
                match cadmpeg_ir::tessellation::TessellationChannel::new(
                    cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Vertex).or_default() += 1,
                }
            }
            (MeshAttributeDomain::Corner, Some(item_size), Some(_)) => {
                let Some(selectors) = attribute.corner_selectors(vertices, triangles) else {
                    *unresolved.entry(MeshAttributeDomain::Corner).or_default() += 1;
                    continue;
                };
                match cadmpeg_ir::tessellation::TessellationChannel::new(
                    cadmpeg_ir::tessellation::ChannelAddressing::Corner { indices: selectors },
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Corner).or_default() += 1,
                }
            }
            (MeshAttributeDomain::Triangle, Some(item_size), Some(count))
                if usize::try_from(count) == Ok(triangles.len()) && item_size == 4 =>
            {
                if u32::try_from(triangles.len()).is_err() {
                    *unresolved.entry(MeshAttributeDomain::Triangle).or_default() += 1;
                    continue;
                }

                let mut indices = Vec::new();

                for index in 0..triangles.len() {
                    indices.push(u32::try_from(index).map_err(|_| {
                        CodecError::Malformed("F3D mesh triangle selector exceeds u32".into())
                    })?);
                }
                match cadmpeg_ir::tessellation::TessellationChannel::new(
                    cadmpeg_ir::tessellation::ChannelAddressing::Triangle { indices },
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Triangle).or_default() += 1,
                }
            }
            (domain, _, _) => *unresolved.entry(domain).or_default() += 1,
        }
    }
    Ok(channels)
}

/// Report mesh attribute channels that the projector left unresolved, grouped by
/// domain.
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

/// Record the `Properties.dat` docstruct declaration on the source metadata.
fn annotate_docstruct(
    ctx: &DecodeContext<'_>,
    attributes: &mut std::collections::BTreeMap<String, String>,
    scan: &ContainerScan,
) -> Result<(), CodecError> {
    let Some(docstruct) = crate::xref::docstruct(ctx, scan)? else {
        return Ok(());
    };
    attributes.insert("docstruct_type".into(), docstruct.doc_type);
    if let Some(subtype) = docstruct.subtype {
        attributes.insert("docstruct_subtype".into(), subtype);
    }
    Ok(())
}

fn failed_target<'t>(
    table: &'t crate::xref::XrefTable,
    failure: &crate::xref::OccurrencePlacementFailure,
) -> Cow<'t, str> {
    table
        .references
        .iter()
        .find(|reference| {
            failure
                .link_names
                .iter()
                .any(|role| role == reference.neutron_role.as_str())
        })
        .map_or(Cow::Borrowed("an unresolved target"), |reference| {
            table.message_name(reference.relative_path.as_str())
        })
}

/// Report a compact legacy placement whose insertion frame is taken as its pose.
fn report_unstated_pose(
    report: &mut DecodeBody,
    table: &crate::xref::XrefTable,
    failure: &crate::xref::OccurrencePlacementFailure,
) {
    push_loss_vec(
        &mut report.losses,
        F3dLossCode::XrefPlacementPoseUnstated,
        format_args!(
            "external occurrence {} has compact legacy placement carrier {:?} for roles {:?}; it stores only the insertion frame, which is taken as its pose because neither a direct operation table nor a component-path carrier states another",
            failed_target(table, failure), failure.carrier_record_index, failure.link_names
        ),
    );
}

/// Report typed occurrence placements whose role path was readable but whose
/// generation-specific payload did not close.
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
        .filter_map(|reference| reference.placement_source.as_ref())
        .filter(|source| crate::xref::legacy_placement_metadata_native(source))
        .count();
    if native_metadata != 0 {
        push_loss_vec(
            &mut report.losses,
            F3dLossCode::XrefPlacementMetadataNative,
            format_args!(
                "{native_metadata} legacy external placement frame(s) retain their source occurrence identity, auxiliary metadata UUID, path discriminator, leading path elements, object prelude and ordinal in native source frames"
            ),
        );
    }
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
            report_unstated_pose(report, table, failure);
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

/// Report structured placements that were ignored because a scope-bound
/// Component Insert construction supplied the transform for the same carrier.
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

/// Geometry carriers a design stores, counted before its transfer is classified.
pub(crate) struct DesignCarriers {
    pub(crate) decoded_meshes: usize,
    pub(crate) unjoined_mesh_containers: usize,
    pub(crate) paramesh_entries: usize,
    /// Binary and text BREP entries, whether or not their payload opened.
    pub(crate) brep_entries: usize,
    /// BREP streams, or `0` where every body that the Design names is in the
    /// past of the design.
    pub(crate) current_brep_streams: usize,
    /// BREP streams that the model-body maps select.
    pub(crate) selected_brep_streams: usize,
    /// Every selected modern model-body map has zero pairs and no basename.
    pub(crate) model_body_maps_explicitly_empty: bool,
    pub(crate) text_brep_streams: usize,
    /// The bodies of the current model: the body-map pairs, and the
    /// bodies-root members where a model-body map can pair them. A member of
    /// a design whose maps are explicitly empty is the body of a rolled-back
    /// item (f3d.md §3.1, "Records of a rolled-back Extrude").
    pub(crate) declared_bodies: usize,
    pub(crate) sketch_entities: usize,
    pub(crate) reference_images: usize,
    /// Parameter scopes whose read item tail sets the rolled-back flag.
    pub(crate) rolled_back_scopes: usize,
    /// Design carriers that state geometry: feature timeline items, indexed
    /// record headers outside the parameter machinery, sketch placements and
    /// relations, component occurrences, mesh features and the other carriers
    /// that name construction or selection. Parameters, parameter scopes,
    /// owners and companions do not count.
    pub(crate) design_records: usize,
    /// A Design metastream entry exists and its design intent decoded and
    /// projected, so `design_records` is a complete count.
    pub(crate) design_decoded: bool,
    /// The XREF table failed to parse, so the document may hold components.
    pub(crate) xref_unparsed: bool,
}

/// Classify the geometry transfer of a design from the carriers it stores.
pub(crate) fn apply_carrier_classification(
    report: &mut DecodeBody,
    carriers: &DesignCarriers,
    assembly: bool,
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
    } else if !assembly {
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
            // One rule for every path: the design is empty when its Design
            // stream was read, the model-body maps are explicitly empty, no
            // mesh container went untransferred, the xref table parsed, and no
            // Design record states geometry.
            let empty = carriers.design_decoded
                && !carriers.xref_unparsed
                && carriers.model_body_maps_explicitly_empty
                && carriers.design_records == 0
                && carriers.sketch_entities == 0
                && carriers.reference_images == 0
                && untransferred_mesh_containers.is_none();
            apply_bodyless_design_classification(report, carriers, empty);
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
}

/// Classify a mesh-body document.
///
/// Mesh bodies use tessellation as their geometry carrier. The report marks
/// geometry as transferred and records vertex precision.
fn apply_mesh_body_classification(
    report: &mut DecodeBody,
    current_brep_streams: usize,
    bodies: usize,
) {
    if current_brep_streams > 0 {
        return;
    }
    report.losses.retain(|loss| {
        !matches!(
            loss.code.taxonomy(),
            LossTaxonomy::GeometryNotTransferred
                | LossTaxonomy::TopologyNotTransferred
                | LossTaxonomy::MissingGeometryStream
        )
    });
    report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(report.transfer.depth(), true);
    push_loss_vec(
        &mut report.losses,
        F3dLossCode::MeshVertexPrecisionReduced,
        format_args!(
            "{bodies} mesh body geometry container(s) store vertex coordinates at f32 precision"
        ),
    );
}

/// Classify a bodyless design whose transferred content requires no BREP.
///
/// The Design segment selects no BREP stream and declares zero bodies.
/// Sketch entities can supply the complete geometry. Reference-image timeline
/// objects are presentation content and require no geometry carrier. A design
/// that is `empty` (the caller's rule) holds neither.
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
    report.losses.retain(|loss| {
        !matches!(
            loss.code.taxonomy(),
            LossTaxonomy::GeometryNotTransferred
                | LossTaxonomy::TopologyNotTransferred
                | LossTaxonomy::MissingGeometryStream
        )
    });
    report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(report.transfer.depth(), true);
    if empty_design {
        report.losses.push(F3dLossCode::EmptyDesign.note(
            "empty design: the document selects no body and declares no body, sketch entity, reference image, or Design record",
        ));
        return;
    }
    // Sketches of rolled-back scopes are among the entities, so the note calls
    // the entities the complete geometry only where no scope is rolled back.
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

/// Reclassify a BREP-less assembly document: its model is the placement of
/// its XREF targets, so producing no geometry is not a loss
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
fn apply_assembly_classification(
    ctx: &DecodeContext<'_>,
    report: &mut DecodeBody,
    scan: &ContainerScan,
    table: &crate::xref::XrefTable,
    model_body_maps_empty: bool,
) -> Result<bool, CodecError> {
    if !crate::xref::is_assembly(ctx, scan, Some(table), model_body_maps_empty)? {
        return Ok(false);
    }
    report.losses.retain(|loss| {
        !(loss.severity >= Severity::Error
            && matches!(
                loss.code.category(),
                LossCategory::Geometry | LossCategory::Topology
            ))
    });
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
                "xref {}: {} -> {} (lineage {}, version {}, {})",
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
    Ok(true)
}

struct XrefPropertyNote<'a>(&'a crate::records::xref::XrefReference);

impl std::fmt::Display for XrefPropertyNote<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "neutronRole {}", self.0.neutron_role)?;
        if !self.0.neutron_data.is_empty() && self.0.neutron_data != self.0.neutron_role.as_str() {
            write!(formatter, ", neutronData {}", self.0.neutron_data)?;
        }
        Ok(())
    }
}

/// A decoded member whose authored source remains available to archive composition.
pub(crate) struct AuthoredDecoded {
    untyped: std::collections::BTreeSet<ArenaClass>,
    pub(crate) scene_sources: crate::scene::Sources,
    pub(crate) operation_poses:
        std::collections::BTreeMap<String, crate::xref::operation_pose::OperationPose>,
    pub(crate) ir: CadIr,
    pub(crate) source: cadmpeg_ir::SourceMeta,
    pub(crate) body: DecodeBody,
    pub(crate) source_fidelity: cadmpeg_ir::SourceFidelity,
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(crate) scope_histories: std::collections::HashMap<String, String>,
    pub(crate) parameters: Vec<crate::design::parameters::Parameter>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    pub(crate) history_owners:
        std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    pub(crate) sketches: crate::design::sketches::Sketches,
    pub(crate) tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    /// The stored records that the design reads.
    pub(crate) records: crate::design_v11::records::Records,
    /// The joints of the assembly scopes, in order of their ids.
    pub(crate) joints: Vec<ScopeJoint>,
}

impl AuthoredDecoded {
    fn clear_projection_inputs(&mut self) {
        self.scope_histories = std::collections::HashMap::new();
        self.parameters = Vec::new();
        self.history_owners = std::collections::HashMap::new();
        self.sketches = crate::design::sketches::Sketches::default();
        self.tail_nodes = None;
        self.records = crate::design_v11::records::Records::default();
        self.joints = Vec::new();
    }

    fn retain_image(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        self.source_fidelity
            .retain_unknown_records("f3d", [preserve_source_image(bytes)])?;
        self.source_fidelity.mark_untyped(
            crate::ids::FILE_SOURCE_IMAGE_ID,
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
    /// Classes of the content the source image holds that no arena carries.
    untyped: std::collections::BTreeSet<cadmpeg_core::decode::ArenaClass>,
    source_attributes: std::collections::BTreeMap<String, String>,
    /// The ASM history of each parameter scope that binds one, by scope id.
    scope_histories: std::collections::HashMap<String, String>,
    parameters: Vec<crate::design::parameters::Parameter>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    history_owners: std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    sketches: crate::design::sketches::Sketches,
    tail_nodes: Option<Vec<crate::design::decode::body_reference_tails::TailBodyNodes>>,
    /// The stored records that the design reads.
    records: crate::design_v11::records::Records,
    joints: Vec<ScopeJoint>,
    native_compact: NativeCompact,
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
    // ASM transfer already charged its delta; admit any remaining neutral entities
    // (sketches, appearances, products) before finalizing.
    ctx.admit_entities(
        u64_from_index(ir.entity_count() + retained.joints.len()),
        admitted_entities,
        "admit F3D entities",
    )?;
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
        cadmpeg_ir::hash::digest::Sha256Digest::digest(scan.source_image)
    } else {
        cadmpeg_ir::hash::digest::Sha256Digest::from_bytes([0; 32])
    };
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(retained.annotations, decode_digest);
    source_fidelity.attach_native_unknown_records(&mut ir, "f3d", retained.unknowns, ctx)?;
    // `header_losses` reported the losses of the scan's parts.
    commit_parts(
        ctx,
        scan.given_up.iter().cloned(),
        &mut ir,
        &mut source_fidelity,
    )?;
    report.losses.extend(commit_parts(
        ctx,
        retained.given_up,
        &mut ir,
        &mut source_fidelity,
    )?);
    let archive_member = matches!(
        report_scope,
        crate::report::ReportScope::ArchiveMember { .. }
    );
    if archive_member {
        report
            .losses
            .extend(crate::tree::state_root_definition(ctx, token, &mut ir)?);
        crate::design::decode::units::state_document_units(scan, &mut ir, &mut report.losses);
    }
    crate::cam::project::collect(ctx, token, scan, &mut ir, &mut report.losses)?;
    let source = crate::report::classify_document(
        scan,
        report_scope,
        retained.source_attributes,
        &mut report,
    )?;
    ir.finalize();
    let mut joints = retained.joints;
    joints.sort_by(|left, right| left.id.cmp(&right.id));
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
        sketches: retained.sketches,
        tail_nodes: retained.tail_nodes,
        records: retained.records,
        joints,
    })
}

/// Commits each given-up part whose stub the document does not hold yet, and
/// returns the loss of each part it commits. A part whose stub the document
/// holds is a span already given up, as when two directory entries name one
/// stored span: it adds no stub and no loss. The stub of an archive entry
/// links to the product definition of the file that holds the archive.
pub(crate) fn commit_parts(
    ctx: &DecodeContext<'_>,
    parts: impl IntoIterator<Item = GivenUpPart>,
    ir: &mut CadIr,
    fidelity: &mut cadmpeg_ir::SourceFidelity,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let owner = file_definition(&ir.model).map(cadmpeg_ir::ids::Identity::from);
    let mut losses = Vec::new();
    for part in parts {
        if fidelity.retained_record(part.id().as_str()).is_some() {
            continue;
        }
        let part = match &owner {
            Some(owner) if part.kind() == container::ENTRY_PART => part.contained_in(owner.clone()),
            _ => part,
        };
        losses.push(part.commit(ctx, ir, fidelity)?);
    }
    Ok(losses)
}

/// The definition the decoded file holds at its top: the prototype of its
/// root occurrences the source places, or with none, of the decoder's
/// stored-frame root occurrences, or with none, the one definition no
/// occurrence places. A stored-frame occurrence places a definition the
/// source holds in the file's design without an occurrence, so beside a
/// source root it is held by that root's definition. Definitions of merged
/// archive members belong to their own files.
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
    let own =
        |definition: &&ProductDefinitionId| !crate::ids::is_member_identity(definition.as_str());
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
            .filter(|definition| !placed.contains(definition))
            .filter(own)
            .collect();
    }
    let mut top = top.into_iter();
    match (top.next(), top.next()) {
        (Some(definition), None) => Some(definition.clone()),
        _ => None,
    }
}

pub(crate) fn preserve_source_image(bytes: &[u8]) -> UnknownRecord {
    UnknownRecord::retained_arc(
        crate::ids::file_source_image_id(),
        0,
        std::sync::Arc::from(bytes),
        Vec::new(),
    )
}

/// The machine-local digest by which the F3D patch path compares two documents
/// it holds; see [`cadmpeg_ir::hash::document_local_sha256`].
pub(crate) fn document_local_sha256(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<String, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        cadmpeg_ir::hash::document_local_sha256(
            ctx,
            ir,
            ir.source.as_ref(),
            "f3d",
            crate::ids::FILE_SOURCE_IMAGE_ID,
        )
    })
}

fn annotation_stream(entry_name: &str) -> Result<StreamHandle, CodecError> {
    let name = crate::ids::native_scope(entry_name);
    let name = cadmpeg_ir::StreamName::try_from(name).map_err(CodecError::malformed)?;
    Ok(StreamHandle::new(name))
}

/// Note `key` as read from the archive member that `source_id` names, with no
/// offset: a native id does not give its record's byte position.
fn note_source_annotation(
    annotations: &mut AnnotationBuilder,
    streams: &std::collections::HashMap<String, StreamHandle>,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    source_id: &str,
    tag: &str,
) {
    if let Some(stream) = crate::ids::record_stream(source_id).and_then(|scope| streams.get(scope))
    {
        annotations.note(key, stream, None, Some(tag));
    }
}

fn mark_planar_z_noise_fields(
    annotations: &mut AnnotationBuilder,
    projected: &cadmpeg_ir::design::ids::SketchEntityId,
    planar_z_noise: Option<[f64; 3]>,
) -> Result<(), cadmpeg_core::CodecError> {
    // Admitted z noise is read as zero, so the projected endpoints are
    // derived rather than byte-exact.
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
        for field in &record.derived_fields {
            annotations.derived(&record.id, field)?;
        }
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

fn note_brep_annotations(
    annotations: &mut AnnotationBuilder,
    records: &[cadmpeg_asm::brep::annotations::AnnotationRecord],
) -> Result<(), CodecError> {
    for run in records.chunk_by(|left, right| left.stream == right.stream) {
        let stream = annotation_stream(&run[0].stream)?;
        for record in run {
            annotations.note(
                &record.id,
                &stream,
                record.offset,
                Some(record.tag.as_str()),
            );
        }
    }
    for record in records {
        for field in &record.derived_fields {
            annotations.derived(&record.id, field)?;
        }
    }
    Ok(())
}

fn populate_annotations_owned(
    ir: &CadIr,
    sketches: &crate::design::sketches::Sketches,
    scan: &ContainerScan,
    native: &F3dNative,
    brep: Option<Vec<cadmpeg_asm::brep::annotations::AnnotationRecord>>,
    unknowns: &[UnknownRecord],
    compact: NativeCompact,
) -> Result<cadmpeg_ir::Annotations, cadmpeg_core::CodecError> {
    let mut annotations = AnnotationBuilder::new();
    let has_brep = brep.is_some();
    if let Some(records) = brep {
        note_brep_annotations(&mut annotations, &records)?;
        drop(records);
    }
    finish_annotations(
        annotations,
        ir,
        sketches,
        scan,
        native,
        (has_brep, unknowns, compact),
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
        note_brep_annotations(&mut annotations, records)?;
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

    // The archive members a native record id can name as its stream.
    let streams = scan
        .entries
        .iter()
        .map(|entry| {
            let name = cadmpeg_ir::stream_name!("f3d:")
                .with_suffix(crate::ids::identity_key_component(&entry.name));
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
        ($family:expr, $tag:literal) => {{
            let rows = &$family;
            let chunk = rows.len().div_ceil(cadmpeg_core::parallelism()).max(4096);
            let parts = crate::scoped::ordered(rows.len().div_ceil(chunk), |index| {
                let mut local = AnnotationBuilder::new();
                for entity in &rows[index * chunk..rows.len().min((index + 1) * chunk)] {
                    let key = cadmpeg_ir::ids::Identity::new(&entity.id)
                        .map_err(CodecError::malformed)?;
                    note_source_annotation(&mut local, &streams, key, &entity.id, $tag);
                }
                Ok::<_, CodecError>(local.build().provenance)
            });
            let mut tables = annotations.build();
            for part in parts {
                tables.provenance.extend(part?);
            }
            annotations = AnnotationBuilder::resume(tables);
        }};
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
    // A history record's annotation key shares the text of its id.
    macro_rules! note_shared {
        ($id:expr, $tag:expr $(,)?) => {{
            let id: &crate::history_records::SharedText = $id;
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
        for entity in &native.design_dimension_locus_pairs {
            note!(&entity.id, "design_dimension_locus_pair");
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_annotation_frames {
            note!(&entity.id, "design_dimension_annotation_frame");
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        let mut companions = crate::history_records::fast_map::FastMap::default();
        for companion in &native.design_parameter_companions {
            if let Some(projected) = constraints_by_native.get(companion.id()) {
                companions
                    .entry((
                        crate::ids::native_stream(companion.id()),
                        companion.record_index(),
                    ))
                    .or_insert(*projected);
            }
        }
        for entity in &native.design_dimension_presentation_frames {
            note!(&entity.id, "design_dimension_presentation_frame");
            let projected = companions.get(&(
                crate::ids::native_stream(&entity.id),
                entity.governing_companion_record_index,
            ));
            if let Some(projected) = projected {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_locus_groups {
            note!(&entity.id, "design_dimension_locus_group");
            if let Some(projected) = constraints_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.design_dimension_null_locus_pairs {
            note!(&entity.id, "design_dimension_null_locus_pair");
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
            note!(&entity.id, "design_sketch_placement");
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
                let constraint =
                    crate::ids::neutral_sketch_constraint_id(&entity.id, entity.record_index);
                note_projected!(&constraint, &entity.id, "sketch_constraint");
            }
        }
        for entity in &native.sketch_points {
            note!(&entity.id, "sketch_point");
            if let Some(projected) = entities_by_native.get(entity.id.as_str()) {
                note_projected!(*projected, &entity.id, "sketch_entity");
            }
            if constraints_by_native.contains_key(entity.id.as_str()) {
                let constraint =
                    crate::ids::neutral_sketch_constraint_id(&entity.id, entity.record_index);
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
        for history in &native.asm_histories {
            note!(&history.id, "history_stream");
            for state in history.states() {
                note!(&state.id, "delta_state");
                for board in &state.bulletin_boards {
                    note_shared!(&board.id, "BulletinBoard");
                    for change in &board.changes {
                        note_shared!(&change.id, "entity_change");
                    }
                }
                for record in &state.records {
                    note_shared!(&record.id, record.name());
                }
            }
        }
    }

    let mut annotations = appearance_annotations(ir, scan, annotations)?;
    if !has_brep {
        if let Some(fallback) = container::select_fallback_brep(scan) {
            let stream = annotation_stream(&fallback.name)?;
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
        .map(|entry| annotation_stream(&entry.name))
        .transpose()?;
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

/// Collect every `native_ref` target across the neutral layers of `ir`.
fn collect_native_refs<'a>(
    model: &'a cadmpeg_ir::document::Model,
    design: &'a cadmpeg_ir::document::Design,
    process: &'a cadmpeg_ir::document::Process,
) -> crate::history_records::fast_map::FastSet<&'a str> {
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    use cadmpeg_ir::ids::Identity;
    use cadmpeg_ir::process::setup::{ProgramStep, Step};

    let mut linked = crate::history_records::fast_map::FastSet::default();
    let mut push = |target: Option<&'a Identity>| {
        if let Some(id) = target {
            linked.insert(id.as_str());
        }
    };
    for row in &model.pmi {
        push(row.native_ref.as_ref());
    }
    for row in &model.presentation_layers {
        push(row.native_ref.as_ref());
    }
    for row in &model.product_definitions {
        push(row.native_ref.as_ref());
    }
    for row in &model.occurrences {
        push(row.native_ref.as_ref());
    }
    for row in &model.declared_measures {
        push(row.native_ref.as_ref());
    }
    for row in &model.assets {
        push(row.native_ref.as_ref());
    }
    for row in &model.appearance_bindings {
        push(row.native_ref.as_ref());
    }
    for row in &model.drawings {
        push(row.native_ref.as_ref());
    }
    for scope in &design.scopes {
        for current in &scope.current {
            push(current.native_ref.as_ref());
        }
    }
    for feature in &design.features {
        push(feature.native_ref.as_ref());
        let link = match &feature.definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => Some(&**link),
            FeatureOperation::Datum(datum) => datum.link.as_ref(),
            _ => None,
        };
        if let Some(link) = link {
            push(link.native_ref.as_ref());
        }
    }
    for row in &design.sketches {
        push(row.native_ref.as_ref());
    }
    for row in &design.sketch_entities {
        push(row.native_ref.as_ref());
    }
    for row in &design.sketch_constraints {
        push(row.native_ref.as_ref());
    }
    for row in &design.spatial_sketches {
        push(row.native_ref.as_ref());
    }
    for row in &design.spatial_sketch_entities {
        push(row.native_ref.as_ref());
    }
    for row in &design.spatial_sketch_constraints {
        push(row.native_ref.as_ref());
    }
    for row in &design.parameters {
        push(row.native_ref.as_ref());
    }
    for row in &design.spreadsheets {
        push(row.native_ref.as_ref());
    }
    for row in &design.sheet_metal_rules {
        push(row.native_ref.as_ref());
    }
    for configuration in &design.configurations {
        push(configuration.native_ref.as_ref());
    }
    for row in &design.arrangements {
        push(row.native_ref.as_ref());
    }
    for row in &design.evaluations {
        push(row.native_ref.as_ref());
    }
    for setup in &process.setups {
        push(setup.native_ref.as_ref());
        let mut pending: Vec<&Step> = setup.steps.iter().collect();
        while let Some(step) = pending.pop() {
            match step {
                Step::Function(function) => push(function.native_ref.as_ref()),
                Step::Folder { steps, .. } => pending.extend(steps),
                Step::Operation(_) => {}
            }
        }
    }
    for row in &process.operations {
        push(row.native_ref.as_ref());
    }
    for row in &process.tools {
        push(row.native_ref.as_ref());
    }
    for row in &process.presets {
        push(row.native_ref.as_ref());
    }
    for program in &process.programs {
        push(program.native_ref.as_ref());
        let mut pending: Vec<&ProgramStep> = program.steps.iter().collect();
        while let Some(step) = pending.pop() {
            match step {
                ProgramStep::Function(function) => push(function.native_ref.as_ref()),
                ProgramStep::Group { steps, .. } => pending.extend(steps),
                ProgramStep::Setup(_) | ProgramStep::Operation(_) => {}
            }
        }
    }
    linked
}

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

/// Remove unlinked root-scope source-backed native records except in arenas
/// listed in `except`, pruning dropped IDs from `annotations.provenance`
/// immediately when provided.
pub(crate) fn compact_root_source_backed_except(
    token: NativeToken,
    ir: &mut CadIr,
    except: &[&str],
    mut annotations: Option<&mut cadmpeg_ir::annotations::Annotations>,
) {
    let linked = collect_native_refs(&ir.model, &ir.design, &ir.process);
    if let Some(namespace) = ir.native.own_get_mut(token) {
        namespace.arenas_mut().retain(|name, records| {
            let arena_name = name.as_str();
            if !F3dNative::is_source_backed_arena(arena_name) || except.contains(&arena_name) {
                return true;
            }
            records.retain(|record| {
                let id = record.id();
                let is_root = id
                    .strip_prefix("f3d:")
                    .is_some_and(|rest| !rest.contains('@'));
                if is_root && !linked.contains(id) {
                    if let Some(annotations) = annotations.as_deref_mut() {
                        annotations.provenance.remove(id);
                    }
                    false
                } else {
                    true
                }
            });
            !records.is_empty()
        });
    }
    if ir
        .native
        .own(token)
        .is_some_and(|namespace| namespace.arenas().is_empty())
    {
        ir.native.own_remove(token);
    }
}

/// Remove unlinked source-backed native records (and their provenance entries)
/// for every document scope whose `source_image` is retained in
/// `source_fidelity`.
pub(crate) fn compact_source_backed_native(
    token: NativeToken,
    ir: &mut CadIr,
    source_fidelity: &mut cadmpeg_ir::SourceFidelity,
) {
    let root_retained = source_fidelity
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .is_some();
    let member_prefixes: crate::history_records::fast_map::FastSet<String> = source_fidelity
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
        let Some(rest) = record_id.strip_prefix("f3d:") else {
            return false;
        };
        if let Some((key, _)) = rest.split_once('@') {
            member_prefixes.contains(key)
        } else {
            root_retained
        }
    };
    let linked = collect_native_refs(&ir.model, &ir.design, &ir.process);
    let mut dropped_ids: Vec<String> = Vec::new();
    if let Some(namespace) = ir.native.own_get_mut(token) {
        namespace.arenas_mut().retain(|name, records| {
            let arena_name = name.as_str();
            if !F3dNative::is_source_backed_arena(arena_name) {
                return true;
            }
            let standalone_only = F3dNative::is_standalone_only_source_backed(arena_name);
            records.retain(|record| {
                let id = record.id();
                let is_root = id
                    .strip_prefix("f3d:")
                    .is_some_and(|rest| !rest.contains('@'));
                let can_omit = if standalone_only {
                    is_root && root_retained
                } else {
                    is_retained(id)
                };
                if can_omit && !linked.contains(id) {
                    dropped_ids.push(id.to_owned());
                    false
                } else {
                    true
                }
            });
            !records.is_empty()
        });
    }
    if !dropped_ids.is_empty() {
        for id in &dropped_ids {
            source_fidelity.annotations.provenance.remove(id.as_str());
        }
    }
    if ir
        .native
        .own(token)
        .is_some_and(|namespace| namespace.arenas().is_empty())
    {
        ir.native.own_remove(token);
    }
}

/// Compact the root scope of `ir`'s `f3d` native namespace to match the
/// `native_ref` set and explicitly supplied arenas of `reference`. Used by the
/// patch completeness check when comparing a reconstructed baseline against a
/// source-image-compacted target.
pub(crate) fn compact_root_source_backed(token: NativeToken, ir: &mut CadIr, reference: &CadIr) {
    let linked = collect_native_refs(&reference.model, &reference.design, &reference.process);
    let supplied_arenas: crate::history_records::fast_map::FastSet<&str> = reference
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
    if let Some(namespace) = ir.native.own_get_mut(token) {
        namespace.arenas_mut().retain(|name, records| {
            if !F3dNative::is_source_backed_arena(name.as_str()) {
                return true;
            }
            if matches!(
                name.as_str(),
                "asm_bulletin_boards" | "asm_entity_changes" | "asm_history_records"
            ) && supplied_arenas.contains(name.as_str())
            {
                return !records.is_empty();
            }
            if supplied_arenas.contains(name.as_str()) {
                records.retain(|record| {
                    let id = record.id();
                    let is_root = id
                        .strip_prefix("f3d:")
                        .is_some_and(|rest| !rest.contains('@'));
                    !is_root || linked.contains(id)
                });
            } else {
                records.retain(|record| {
                    let id = record.id();
                    let is_root = id
                        .strip_prefix("f3d:")
                        .is_some_and(|rest| !rest.contains('@'));
                    !is_root
                });
            }
            !records.is_empty()
        });
    }
    if ir
        .native
        .own(token)
        .is_some_and(|namespace| namespace.arenas().is_empty())
    {
        ir.native.own_remove(token);
    }
}

pub(crate) fn release_projection_inputs(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
) {
    if ctx.wants_native("f3d") {
        return;
    }
    // A neutral record's native_ref must resolve even when the caller
    // does not otherwise read the namespace (Part 10, Scope and linkage).
    let linked = ir
        .model
        .occurrences
        .iter()
        .map(|row| &row.native_ref)
        .chain(ir.model.assets.iter().map(|row| &row.native_ref))
        .chain(ir.design.features.iter().map(|row| &row.native_ref))
        .chain(ir.design.parameters.iter().map(|row| &row.native_ref))
        .chain(ir.design.configurations.iter().map(|row| &row.native_ref))
        .chain(ir.design.evaluations.iter().map(|row| &row.native_ref))
        .flatten()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .collect::<std::collections::HashSet<_>>();
    let history = ctx.wants(Product::ModelingHistory);
    let Some(namespace) = ir.native.own_get_mut(token) else {
        return;
    };
    namespace.arenas_mut().retain(|name, records| {
        if name.as_str() == DELTA_STATES || (!history && name.as_str() != "unknowns") {
            records.retain(|record| linked.contains(record.id()));
        }
        !records.is_empty()
    });
    if namespace.arenas().is_empty() {
        ir.native.own_remove(token);
    }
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

/// A bare EOF delta-state identifier is an empty partition boundary, not a
/// historical record. Every other declared history tail remains conservative.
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
}

enum SingleBrepSlot {
    Stream(ModelStream),
    Beside(BesidePrereqs),
}

enum PendingBeside {
    Direct(cadmpeg_core::decode::Forked<BesidePrereqs>),
    Trace(BesidePrereqs, cadmpeg_core::decode::DecodeTrace),
    Single(cadmpeg_core::decode::Forked<SingleBrepSlot>),
}

fn decode_beside<'a>(
    ctx: &DecodeContext<'a>,
    scan: &ContainerScan<'a>,
    mode: prereqs::PrereqMode,
) -> Result<BesidePrereqs, CodecError> {
    let mut prereqs = prereqs::decode_with_mode(ctx, scan, mode)?;
    let material_assets = materials::decode_assets(ctx, scan)?;
    prereqs.design_material_assignments = material_assets.design_assignments();
    Ok(BesidePrereqs {
        prereqs,
        material_assets,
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

fn reserve_additional_brep_capacities(brep: &mut Brep, totals: &BrepCapacities) {
    macro_rules! reserve_asm {
        ($($field:ident),+ $(,)?) => {
            $(
                if totals.$field > 0 {
                    brep.asm.$field.reserve(totals.$field);
                }
            )+
        };
    }
    macro_rules! reserve_brep {
        ($($field:ident),+ $(,)?) => {
            $(
                if totals.$field > 0 {
                    brep.$field.reserve(totals.$field);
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

fn reserve_remaining_brep_capacities(brep: &mut Brep, totals: &BrepCapacities) {
    macro_rules! reserve_asm {
        ($($field:ident),+ $(,)?) => {
            $(
                if let Some(extra) = totals.$field.checked_sub(brep.asm.$field.len()) {
                    if extra > 0 {
                        brep.asm.$field.reserve(extra);
                    }
                }
            )+
        };
    }
    macro_rules! reserve_brep {
        ($($field:ident),+ $(,)?) => {
            $(
                if let Some(extra) = totals.$field.checked_sub(brep.$field.len()) {
                    if extra > 0 {
                        brep.$field.reserve(extra);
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
    given_up: Vec<GivenUpPart>,
    part: Option<Brep>,
    visibilities: Vec<crate::records::bodies::BodyVisibility>,
    resolved_kernel: Option<crate::container::KernelFraming>,
}

#[cfg_attr(test, derive(Default))]
struct SelectedBreps {
    solved: std::collections::BTreeMap<String, Box<[u8]>>,
    prereq_mode: prereqs::PrereqMode,
    selected_body_keys: std::collections::HashMap<String, std::collections::HashSet<u64>>,
    /// Every selector of the Design body maps of each blob, history-only
    /// pairs included.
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
        if breps.len() == 1 && workers >= 2 {
            let (streams, pending) = self.decode(ctx, scan, breps, workers);
            merge(breps, streams)?;
            self.solved.remove(&breps[0].name);
            return Ok(pending);
        }
        let mut wave_ranges = Vec::new();
        let mut pos = 0;
        while pos < breps.len() {
            let mut end = pos + 1;
            let mut weight = breps[pos].uncompressed_len;
            while end < breps.len() {
                let next_w = breps[end].uncompressed_len;
                let Some(sum) = weight.checked_add(next_w) else {
                    break;
                };
                if sum > wave_bytes {
                    break;
                }
                weight = sum;
                end += 1;
            }
            wave_ranges.push(pos..end);
            pos = end;
        }
        let schedule = cadmpeg_core::decode::ForkOptions {
            workers,
            max_inflight_weight: Some(inflight_bytes),
        };
        if wave_ranges.len() == 1 {
            let wave = &breps[wave_ranges[0].clone()];
            let (forks, wave_pending) = ctx.fork_each_with_beside(
                schedule,
                wave,
                |candidate| candidate.uncompressed_len,
                |local, candidate| self.stream(local, scan, candidate).ok(),
                Some(|local: &DecodeContext<'_>| decode_beside(local, scan, self.prereq_mode).ok()),
            );
            let mut streams = forks
                .into_iter()
                .map_while(|fork| ctx.commit_fork(&fork).then_some(Ok(fork.value)))
                .collect::<Vec<_>>();
            let done = streams.len();
            let all_committed = done == wave.len();
            for candidate in &wave[done..] {
                streams.push(self.stream(ctx, scan, candidate));
            }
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
        let (all_committed, beside_out) = crate::scoped::scope(|scope| {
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
            for range in wave_ranges {
                let wave = &breps[range];
                let forks = ctx.fork_each_with(
                    schedule,
                    wave,
                    |candidate| candidate.uncompressed_len,
                    |local, candidate| self.stream(local, scan, candidate).ok(),
                );
                let mut streams = forks
                    .into_iter()
                    .map_while(|fork| ctx.commit_fork(&fork).then_some(Ok(fork.value)))
                    .collect::<Vec<_>>();
                let done = streams.len();
                if done < wave.len() {
                    all_committed = false;
                }
                for candidate in &wave[done..] {
                    streams.push(self.stream(ctx, scan, candidate));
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

    fn decode<'a>(
        &'a self,
        ctx: &'a DecodeContext<'a>,
        scan: &'a ContainerScan<'a>,
        breps: &'a [&'a BrepFacts],
        workers: usize,
    ) -> (Vec<Result<ModelStream, CodecError>>, Option<PendingBeside>) {
        if breps.len() == 1 && workers >= 2 {
            let slots = [true, false];
            let forks = ctx.fork_each_with(
                cadmpeg_core::decode::ForkOptions {
                    workers,
                    max_inflight_weight: None,
                },
                &slots,
                |&is_brep| if is_brep { 2 } else { 1 },
                |local, &is_brep| {
                    if is_brep {
                        self.stream(local, scan, breps[0])
                            .ok()
                            .map(SingleBrepSlot::Stream)
                    } else {
                        decode_beside(local, scan, self.prereq_mode)
                            .ok()
                            .map(SingleBrepSlot::Beside)
                    }
                },
            );
            let mut iter = forks.into_iter();
            if let (Some(stream_fork), Some(beside_fork)) = (iter.next(), iter.next()) {
                if ctx.commit_fork(&stream_fork) {
                    if let SingleBrepSlot::Stream(stream) = stream_fork.value {
                        return (vec![Ok(stream)], Some(PendingBeside::Single(beside_fork)));
                    }
                }
            }
            return (vec![self.stream(ctx, scan, breps[0])], None);
        }
        let (forks, pending) = ctx.fork_each_with_beside(
            cadmpeg_core::decode::ForkOptions {
                workers,
                max_inflight_weight: None,
            },
            breps,
            |candidate| candidate.uncompressed_len,
            |local, candidate| self.stream(local, scan, candidate).ok(),
            Some(|local: &DecodeContext<'_>| decode_beside(local, scan, self.prereq_mode).ok()),
        );
        let mut streams = forks
            .into_iter()
            .map_while(|fork| ctx.commit_fork(&fork).then_some(Ok(fork.value)))
            .collect::<Vec<_>>();
        let done = streams.len();
        let remaining = &breps[done..];
        for candidate in remaining {
            streams.push(self.stream(ctx, scan, candidate));
        }
        (
            streams,
            if remaining.is_empty() {
                pending.map(PendingBeside::Direct)
            } else {
                None
            },
        )
    }

    /// Keep the selection and identity charges in the same transaction as framing.
    fn stream(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &ContainerScan<'_>,
        candidate: &BrepFacts,
    ) -> Result<ModelStream, CodecError> {
        let Self {
            selected_body_keys,
            map_selectors,
            all_body_visibility,
            qualify_ids,
            only_history_bodies,
            ..
        } = self;
        let (decoded_part, resolved_kernel) = try_decode_brep(
            ctx,
            scan,
            candidate,
            self.solved.get(&candidate.name).map(AsRef::as_ref),
        )?;
        let Some(mut part) = decoded_part else {
            let kernel = resolved_kernel.as_ref().or(candidate.kernel.as_ref());
            let (cause, reason) = match kernel {
                Some(crate::container::KernelFraming::Asm { .. }) => (
                    Cause::Unreadable,
                    "F3D BREP entry: its ASM record stream does not frame",
                ),
                Some(crate::container::KernelFraming::Acis(_)) => (
                    Cause::Undecoded,
                    "F3D BREP entry: the decoder reads no ACIS binary record stream",
                ),
                Some(crate::container::KernelFraming::Text { .. }) => (
                    Cause::Undecoded,
                    "F3D BREP entry: the decoder reads no text kernel stream",
                ),
                None => (
                    Cause::Unreadable,
                    "F3D BREP entry: it stores no kernel stream header",
                ),
            };
            let given_up = scan.give_up_entry(
                ctx,
                &candidate.name,
                cause,
                crate::loss::give_up_error(cause, reason),
            )?;
            return Ok(ModelStream {
                outcome: ModelBrepOutcome::Failed {
                    stream: candidate.name.clone(),
                },
                given_up: given_up.into_iter().collect(),
                part: None,
                visibilities: Vec::new(),
                resolved_kernel,
            });
        };
        let blob_name = candidate.name.rsplit('/').next().unwrap_or(&candidate.name);
        part.sketch_region_bodies_omitted = part.omit_sketch_region_bodies(
            ctx,
            selected_body_keys
                .get(blob_name)
                .map_or(0, std::collections::HashSet::len),
        )?;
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
        let no_bodies = part.sketch_region_bodies_omitted != 0 && part.asm.bodies.is_empty();
        let holds_geometry = !part.asm.surfaces.is_empty()
            || !part.asm.points.is_empty()
            || !part.asm.faces.is_empty();
        if let Some(keys) = selected_body_keys
            .get(blob_name)
            .filter(|_| !no_bodies && holds_geometry)
        {
            part.retain_body_keys(ctx, keys, reads_ordinals)?;
        }
        // The give-up follows the body selection, so that each shell it
        // marks is a shell the document keeps.
        let given_up = part.give_up_withheld(
            ctx,
            scan,
            &candidate.name,
            qualify_ids
                .then(|| crate::brep::brep_identity_namespace(&candidate.name))
                .flatten(),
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
                given_up,
                part: None,
                visibilities,
                resolved_kernel,
            });
        }
        let mut body_selectors = match selected_body_keys.get(blob_name) {
            Some(keys) => part.body_selectors_for(keys, reads_ordinals)?,
            None => part.body_selectors(),
        };
        for body in &mut part.asm.bodies {
            if let Some(visibility) = body_selectors
                .get(&body.id)
                .and_then(|selector| body_visibility_for(all_body_visibility, blob_name, *selector))
            {
                body.visible = Some(crate::records::bodies::body_is_shown(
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
            part.qualify_ids(ctx, crate::ids::ID_FORMAT, namespace)?;
            body_selectors = match selected_body_keys.get(blob_name) {
                Some(keys) => part.body_selectors_for(keys, reads_ordinals)?,
                None => part.body_selectors(),
            };
        }
        for body in &part.asm.bodies {
            if let Some((body_selector, visibility)) =
                body_selectors.get(&body.id).and_then(|selector| {
                    body_visibility_for(all_body_visibility, blob_name, *selector)
                        .map(|visibility| (*selector, visibility))
                })
            {
                let id =
                    crate::ids::native_scoped_id(&candidate.name, "body-visibility", body_selector);

                let visibility = crate::records::bodies::BodyVisibility::try_from(
                    crate::records::bodies::BodyVisibilityWire {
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
            given_up,
            part: Some(part),
            visibilities,
            resolved_kernel,
        })
    }
}

/// Frame and decode one Design-selected or explicit fallback BREP SAB stream.
///
/// Return `None` when the header or record framing cannot be read.
fn try_decode_brep(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    brep_entry: &BrepFacts,
    solved: Option<&[u8]>,
) -> Result<(Option<Brep>, Option<crate::container::KernelFraming>), CodecError> {
    if brep_entry.lazy {
        return scan.with_entry_bytes(&brep_entry.name, |bytes| {
            let kernel = if asm_header::has_asm_magic(bytes) {
                asm_header::parse(bytes).map(|header| crate::container::KernelFraming::Asm {
                    solved_record_limit: asm_header::solved_record_limit_with_header(
                        bytes, &header,
                    ),
                    header,
                })
            } else {
                cadmpeg_asm::acis_header::parse(bytes).map(crate::container::KernelFraming::Acis)
            };
            let Some(crate::container::KernelFraming::Asm {
                header,
                solved_record_limit,
            }) = kernel.as_ref()
            else {
                return Ok((None, kernel));
            };
            let Some(start) = asm_header::record_stream_start(bytes) else {
                return Ok((None, kernel));
            };
            let framed = sab::frame_for_header(
                ctx,
                bytes,
                start,
                solved_record_limit.unwrap_or(bytes.len()),
                header.width,
                &header.metadata,
                solved_record_limit.is_none(),
            );
            let records = match framed {
                Ok(r) if !r.is_empty() => r,
                Err(cadmpeg_asm::stream_error::StreamFailure::Resource(error)) => {
                    return Err(error.into());
                }
                Err(cadmpeg_asm::stream_error::StreamFailure::Operation(error)) => {
                    return Err(error.into_codec_error());
                }
                _ => return Ok((None, kernel)),
            };
            let inner_workers = if bytes.len() >= (16 << 20) {
                let total = cadmpeg_core::parallelism();
                if total >= 2 {
                    (total / 2).clamp(2, 8)
                } else {
                    1
                }
            } else {
                1
            };
            let decoded = brep::decode_with_workers(
                ctx,
                &records,
                bytes,
                &brep_entry.name,
                crate::ids::ID_FORMAT,
                inner_workers,
            )?;
            Ok((Some(decoded), kernel))
        });
    }
    let Some(crate::container::KernelFraming::Asm {
        header,
        solved_record_limit,
    }) = &brep_entry.kernel
    else {
        return Ok((None, None));
    };
    let width = header.width;

    let bytes = match solved {
        Some(bytes) => bytes,
        None => scan.entry_bytes(&brep_entry.name)?,
    };
    let Some(start) = asm_header::record_stream_start(bytes) else {
        return Ok((None, None));
    };
    // A stream without a delta-state boundary is history-less: its final
    // `End-of-ASM-data` record ends at EOF without the `0x11` terminator, so
    // it needs the EOF-tolerant framer used for the history partition.
    let framed = sab::frame_for_header(
        ctx,
        bytes,
        start,
        solved_record_limit.unwrap_or(bytes.len()),
        width,
        &header.metadata,
        solved_record_limit.is_none(),
    );
    let records = match framed {
        Ok(r) if !r.is_empty() => r,
        Err(cadmpeg_asm::stream_error::StreamFailure::Resource(error)) => return Err(error.into()),
        Err(cadmpeg_asm::stream_error::StreamFailure::Operation(error)) => {
            return Err(error.into_codec_error());
        }
        _ => return Ok((None, None)),
    };

    brep::decode(
        ctx,
        &records,
        bytes,
        &brep_entry.name,
        crate::ids::ID_FORMAT,
    )
    .map(|decoded| (Some(decoded), None))
}

/// Assemble the IR document from the decoded B-rep graph.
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
        source_attributes_and_tolerances(scan, primary_model_brep)?;
    ir.tolerances = tolerances;
    let Brep {
        asm,
        sketch_curve_links,
        persistent_design_links,
        persistent_subentity_tags,
        creation_timestamps,
        sketch_region_bodies_omitted: _,
        ordinal_blobs: _,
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

/// Smallest linear tolerance, in millimeters, that the analytic sketch, profile
/// and region comparisons in this crate act on.
const MIN_ANALYTIC_LINEAR_TOLERANCE_MM: f64 = 1.0e-7;

/// Admit each optional kernel tolerance independently. An unrepresentable value
/// leaves the document default; reports diagnose it from the retained header.
/// A valid `resabs` below the analytic floor remains unsupported because it
/// cannot drive profile and region matching at the declared precision.
fn admit_kernel_tolerances(
    resabs: Option<f64>,
    resnor: Option<f64>,
) -> Result<Tolerances, CodecError> {
    let mut tolerances = Tolerances::default();
    if let Some(linear) =
        resabs.and_then(|value| cadmpeg_ir::scalar::PositiveLength::new(value * 10.0))
    {
        if linear.get() < MIN_ANALYTIC_LINEAR_TOLERANCE_MM {
            return Err(CodecError::NotImplemented(format!(
                "kernel header resabs {} mm is below the analytic linear \
                 tolerance floor {MIN_ANALYTIC_LINEAR_TOLERANCE_MM} mm",
                linear.get()
            )));
        }
        tolerances.linear = linear;
    }
    if let Some(angular) = resnor.and_then(cadmpeg_ir::scalar::PositiveAngle::new) {
        tolerances.angular = angular;
    }
    Ok(tolerances)
}

/// Source metadata attributes and kernel tolerances from the primary model BREP header.
fn source_attributes_and_tolerances(
    scan: &ContainerScan,
    primary_model_brep: &BrepFacts,
) -> Result<(std::collections::BTreeMap<String, String>, Tolerances), CodecError> {
    let mut attributes = std::collections::BTreeMap::new();
    if let Some(folder) = scan.design_asset_folder() {
        {
            let copy = folder.to_owned();
            attributes.insert("asset_folder".to_owned(), copy);
        }
    }
    {
        let copy = primary_model_brep.name.clone();
        attributes.insert("active_brep".to_owned(), copy);
    }
    if let Some(unit) = crate::design::decode::units::decode_document_length_unit(scan) {
        attributes.insert("modeling_length_unit".to_owned(), unit);
    }

    let mut tolerances = Tolerances::default();
    if let Some(h) = primary_model_brep
        .kernel
        .as_ref()
        .and_then(crate::container::KernelFraming::model_metadata)
    {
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
        tolerances = admit_kernel_tolerances(h.linear, h.angular)?;
    }

    Ok((attributes, tolerances))
}

/// Loss report for a successful geometry decode.
struct KindCounts<'a>(&'a std::collections::BTreeMap<String, usize>);

impl std::fmt::Display for KindCounts<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, (name, count)) in self.0.iter().enumerate() {
            if index != 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{name}={count}")?;
        }
        Ok(())
    }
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
    if decoded.sketch_region_bodies_omitted > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::SketchRegionBodyOmitted,
            format_args!(
                "{} sketch-region body record(s) of a keyless BREP blob are not model bodies and stay in the BREP stream.",
                decoded.sketch_region_bodies_omitted
            ),
        );
    }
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
        .flatten()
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
    for face in &decoded.asm.unbounded_faces {
        push_loss_vec(
            &mut losses,
            F3dLossCode::TopologyFaceBoundaryUnstated,
            format_args!(
                "ASM face record {} states no loop on a {}, which no face covers whole: face {} is stated partial",
                face.record_index,
                face.surface_kind,
                face.face.as_str()
            ),
        );
    }
    if s.unknown_surface_faces() > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::SurfaceShapeNotDecoded,
            format_args!(
                "{} face(s) rest on spline/procedural surfaces whose shape was not decoded into a \
             typed carrier (the resolved subtype has no supported solved B-spline cache \
             or evaluable construction); the face, its loops, and trims are emitted with an unknown-geometry \
             surface linking to the preserved record bytes. Topology is transferred; the \
             underlying surface shape is not. Native kinds: {}.",
                s.unknown_surface_faces(),
                KindCounts(&s.unknown_surface_kinds)
            ),
        );
    }
    if s.mesh_surface_faces > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::MeshSurfaceSentinel,
            format_args!(
                "{} face(s) use zero-payload mesh_surface sentinels. Their exact surfaces are absent by definition; the emitted unknown surface preserves that distinction from tessellation attributes.",
                s.mesh_surface_faces
            ),
        );
    }
    if s.procedural_curve_edges() > 0 {
        let mut edge_ids = decoded
            .asm
            .undecoded_procedural_curve_edges
            .iter()
            .map(|edge| edge.edge.as_str())
            .collect::<Vec<_>>();
        edge_ids.sort_unstable();
        edge_ids.dedup();
        let edges_suffix = if edge_ids.is_empty() {
            String::new()
        } else {
            format!(" Edges: {}.", edge_ids.join(", "))
        };
        push_loss_vec(
            &mut losses,
            F3dLossCode::ProceduralCurveUndecoded,
            format_args!(
                "{} edge(s) reference a procedural intcurve/spline 3D curve with no decodable inline \
             B-spline cache; the edge was emitted with its vertices and parameter range but no \
             attributed curve carrier. Native kinds: {}.{}",
                s.procedural_curve_edges(),
                KindCounts(&s.procedural_curve_kinds),
                edges_suffix,
            ),
        );
    }
    if !decoded.asm.approximated_procedural_curve_edges.is_empty() {
        let max_residual = decoded
            .asm
            .approximated_procedural_curve_edges
            .iter()
            .map(|edge| edge.max_residual)
            .fold(0.0_f64, f64::max);
        let mut edge_ids = decoded
            .asm
            .approximated_procedural_curve_edges
            .iter()
            .map(|edge| edge.edge.as_str())
            .collect::<Vec<_>>();
        edge_ids.sort_unstable();
        edge_ids.dedup();
        push_loss_vec(
            &mut losses,
            F3dLossCode::ProceduralCurveApproximated,
            format_args!(
                "{} cacheless procedural intcurve edge(s) recovered with a fitted cubic B-spline \
             approximation along adjacent surfaces (max residual {max_residual:.3e} mm): {}.",
                decoded.asm.approximated_procedural_curve_edges.len(),
                edge_ids.join(", "),
            ),
        );
    }
    if s.undecoded_pcurve_refs() > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::PcurveUndecoded,
            format_args!(
                "{} coedge(s) carry an explicit UV pcurve reference with no decodable 2D \
             carrier on the face surface's parameterization; those coedges were emitted \
             without a pcurve. Native kinds: {}.",
                s.undecoded_pcurve_refs(),
                KindCounts(&s.undecoded_pcurve_kinds)
            ),
        );
    }
    if s.partial_procedural_supports > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::BlendSupportPartial,
            format_args!(
                "{} rolling-ball blend definition(s) retain their signed radius and solved cache, but only one of two native supports resolved.",
                s.partial_procedural_supports
            ),
        );
    }
    if s.helix_axes_assumed > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::HelixAxisAssumed,
            format_args!(
                "{} helix curve record(s) store the zero vector as the axis; each curve keeps its stored center, major, minor and pitch vectors, apex factor and interval, and its axis is stated as the unit vector of the stored major x minor.",
                s.helix_axes_assumed
            ),
        );
    }
    if s.other_records() > 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::SolvedRecordUntyped,
            format_args!(
                "{} solved-record application/refinement record(s) were not transferred: {}.",
                s.other_records(),
                KindCounts(&s.other_record_kinds)
            ),
        );
    }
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
    unknowns: &mut Vec<UnknownRecord>,
    brep: &BrepFacts,
) -> Result<(), CodecError> {
    let id = UnknownId::mint(crate::ids::native_scoped_id(&brep.name, "unknown", 0_u64)).map_err(
        |error| {
            CodecError::malformed(format_args!(
                "F3D BREP name cannot form an unknown-record identity: {error}"
            ))
        },
    )?;
    let digest = brep.sha256.as_str().to_owned();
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

    if let Some(brep) = container::select_fallback_brep(scan) {
        {
            let copy = brep.name.clone();
            attributes.insert("active_brep".to_owned(), copy);
        }
        if let Some(h) = brep
            .kernel
            .as_ref()
            .and_then(crate::container::KernelFraming::model_metadata)
        {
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
            ir.tolerances = admit_kernel_tolerances(h.linear, h.angular)?;
        }

        append_metadata_unknown(&mut unknowns, brep)?;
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

/// Report the selected model carrier and its decode outcome.
fn container_losses(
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
        // The text carrier is present but its decode produced no geometry.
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
        F3dLossCode::MaterialNotTransferred.note(
            "Materials/appearances (.protein assets, ACT/design assignments) were not \
             transferred.",
        ),
    ];

    // An absent carrier and an unselectable carrier produce different findings.
    // Full decode rejects an ambiguous selection before it builds this report.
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

/// Resolve the appearance loss note against the appearances in the IR.
///
/// The report adds this note before appearance decoding. This function removes
/// it when the IR carries a complete document-local catalog and keeps it when a
/// serialized assignment failed to resolve.
pub(crate) fn reconcile_appearance_loss(
    report: &mut DecodeBody,
    ir: &CadIr,
    has_topology_assignments: bool,
) {
    if ir.model.appearances.is_empty() {
        return;
    }
    if has_topology_assignments && ir.model.appearance_bindings.is_empty() {
        if let Some(loss) = report
            .losses
            .iter_mut()
            .find(|loss| loss.code.category() == LossCategory::Material)
        {
            loss.message = format!(
                "{} Protein appearance asset(s) were decoded, but no topology assignment was resolved.",
                ir.model.appearances.len()
            );
        }
        return;
    }
    report
        .losses
        .retain(|loss| loss.code.category() != LossCategory::Material);
}

/// Join per-face appearance assignments to BREP faces through the face GUID
/// carried by each face's `NEUTRON_Material_attrib_def` attribute
/// ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).
pub(crate) fn resolve_face_appearance_bindings(
    ir: &mut CadIr,
    face_assignments: &[materials::FaceAppearanceAssignment],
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
    let mut malformed = 0_usize;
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
            crate::bytes::is_guid_hyphenated(value)
                && value.bytes().all(|byte| !byte.is_ascii_uppercase())
        });
        let (1, Some(face_guid), None) =
            (material_name_count, face_guids.next(), face_guids.next())
        else {
            malformed += 1;
            continue;
        };
        if *guid_by_face.entry(face).or_insert(face_guid) != face_guid {
            malformed += 1;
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
    let regions = ir
        .geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect::<HashMap<_, _>>();
    let shells = ir
        .geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
        .collect::<HashMap<_, _>>();
    let places = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .map(|(index, face)| (&face.id, (index, shells.get(&face.shell).copied())))
        .collect::<HashMap<_, _>>();
    let appearance_index = AppearanceIndex::new(&ir.model.appearances);
    let shown = |token: &crate::records::references::DesignVisualToken| {
        appearance_index
            .token(&ir.model.appearances, token)
            .appearance()
    };
    let mut new_bindings = Vec::new();
    let mut colors = Vec::new();
    let mut losses = Vec::new();
    let mut unresolved = 0_usize;
    let mut own_body = 0_usize;
    let mut assumed = 0_usize;
    let mut colorless = 0_usize;
    let mut several = 0_usize;
    let mut assumed_tokens = 0_usize;
    for (face_guid, entries) in entries_by_guid {
        let Some(faces) = faces_by_guid.get(face_guid) else {
            continue;
        };
        let mut unselected = 0_usize;
        for face in faces {
            let place = places.get(*face).copied();
            let choice = FaceChoice::for_face(&entries, place.and_then(|(_, body)| body), shown);
            if let Some((color, (index, _))) = choice.color.zip(place) {
                colors.push((index, color));
            }
            colorless += usize::from(choice.colors_differ);
            let Some(visual_guid) = choice.visual_guid else {
                unselected += 1;
                continue;
            };
            match choice.origin {
                ChoiceOrigin::Stated => {}
                ChoiceOrigin::OwnBody => own_body += 1,
                ChoiceOrigin::Assumed => assumed += 1,
            }
            let appearance = match appearance_index.token(&ir.model.appearances, visual_guid) {
                Selection::One(appearance) => appearance,
                Selection::Assumed(appearance) => {
                    assumed_tokens += 1;
                    appearance
                }
                Selection::Several => {
                    several += 1;
                    continue;
                }
                Selection::Absent => {
                    unresolved += 1;
                    continue;
                }
            };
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
            let id =
                crate::ids::face_appearance_binding_id(face_guid, visual_guid.identity_key(), face)
                    .map_err(|error| {
                        CodecError::malformed(format_args!(
                            "F3D face appearance binding identity is invalid: {error}"
                        ))
                    })?;
            new_bindings.push(AppearanceBinding {
                // The face id completes the key: one appearance attribute GUID
                // reaches every face carrying it, so the assignment pair alone
                // repeats across those faces.
                id,
                target: target.into(),
                appearance: appearance_id,
                precedence: None,
                source_entity_id: None,
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
        }
        if unselected != 0 {
            losses.push(F3dLossCode::FaceAppearanceAmbiguous.note(format!(
                "{unselected} face(s) share a material GUID with distinct visual tokens; \
                 the face appearance was not selected. Assignment records remain in the source image."
            )));
        }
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
    if own_body != 0 {
        losses.push(F3dLossCode::FaceAppearanceAmbiguous.note(format!(
            "{own_body} face(s) share a material GUID with entries that differ and take the one in the record of their own body; that this record gives their appearance is assumed (DR-4320)."
        )));
    }
    if assumed != 0 {
        losses.push(F3dLossCode::FaceAppearanceAmbiguous.note(format!(
            "{assumed} face(s) take the appearance of an entry, although the record of their own body is not known to store one, stores several that differ, or stores one whose visual token selects no decoded appearance; that the entry applies to them is assumed (DR-4320)."
        )));
    }
    if colorless != 0 {
        losses.push(F3dLossCode::FaceAppearanceAmbiguous.note(format!(
            "{colorless} face(s) have entries with different colours and state none of these; the assignment records remain in the source image."
        )));
    }
    if unresolved != 0 {
        losses.push(F3dLossCode::FaceAppearanceUnresolved.note(format!(
            "{unresolved} face(s) name a visual token that no decoded appearance has; the assignment records remain in the source image."
        )));
    }
    if malformed != 0 {
        losses.push(F3dLossCode::FaceAppearanceUnresolved.note(format!(
            "{malformed} face material attribute(s) do not name one face GUID, or name another one than an earlier attribute of the face; they select no appearance."
        )));
    }
    if several != 0 {
        losses.push(F3dLossCode::FaceAppearanceUnresolved.note(format!(
            "{several} face(s) name a visual token that several decoded appearances have, which differ (DR-4246A); the assignment records remain in the source image."
        )));
    }
    if assumed_tokens != 0 {
        losses.push(F3dLossCode::VisualTokenAssumed.note(format!(
            "{assumed_tokens} face(s) name a visual token that several decoded appearances have, and take the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A)."
        )));
    }
    Ok(losses)
}

/// Charge the faces with an appearance entry that is not read. The face GUID
/// of such an entry joins as in [`resolve_face_appearance_bindings`].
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
            "{} face(s) have an appearance entry that is not read: the version of its record, its library, its selector, or another member has no known form, or its colour differs from that of its appearance (DR-4320). {bound} of them take the appearance of another entry. The entries remain in the source image.",
            faces.len()
        ))
    })
}

/// Fill absent explicit topology colors from uniquely bound appearance assets.
/// Native RGB/truecolor attributes remain authoritative on the same target.
fn insert_appearance_color<'a, K: Eq + std::hash::Hash>(
    colors: &mut std::collections::HashMap<&'a K, Option<cadmpeg_ir::topology::Color>>,
    id: &'a K,
    color: cadmpeg_ir::topology::Color,
) {
    if let Some(existing) = colors.get_mut(id) {
        *existing = None;
    } else {
        colors.insert(id, Some(color));
    }
}

/// Multiply the opacity of each body into its display colour and the display
/// colours of its faces. Returns the loss of the bodies without a colour,
/// whose opacity has no home, and that of the assumed display members.
fn apply_body_opacities(
    ir: &mut CadIr,
    visibilities: &[crate::records::bodies::BodyVisibility],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let assumed = visibilities
        .iter()
        .filter(|visibility| {
            visibility
                .display
                .is_some_and(crate::records::bodies::BodyDisplay::is_assumed)
        })
        .count();
    if assumed != 0 {
        losses.push(F3dLossCode::BodyDisplayAssumed.note(format!(
            "{assumed} body or bodies are hidden or translucent by a body-presentation record of a type version other than {}; its display members are assumed to mean what they mean in that version (DR-4238).",
            crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION
        )));
    }
    let opacities = visibilities
        .iter()
        .filter_map(|visibility| Some((&visibility.body, visibility.display?.opacity)))
        .filter(|(_, opacity)| *opacity < 1.0)
        .map(|(body, opacity)| (body, f64::from(opacity)))
        .collect::<std::collections::HashMap<_, _>>();
    if opacities.is_empty() {
        return losses;
    }
    let mut transparent = 0_usize;
    let mut fade = |color: &mut Option<cadmpeg_ir::topology::Color>, opacity: f64| {
        transparent += usize::from(color.is_some_and(|color| color.a() < 1.0));
        let faded = color.and_then(|color| {
            cadmpeg_ir::topology::Color::new(color.r(), color.g(), color.b(), color.a() * opacity)
        });
        if faded.is_some() {
            *color = faded;
        }
        faded.is_some()
    };
    let regions = ir
        .geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect::<std::collections::HashMap<_, _>>();
    let shells = ir
        .geometry
        .shells
        .iter()
        .filter_map(|shell| {
            let opacity = opacities.get(*regions.get(&shell.region)?)?;
            Some((&shell.id, *opacity))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut painted = 0_usize;
    for face in &mut ir.geometry.faces {
        if let Some(opacity) = shells.get(&face.shell) {
            painted += usize::from(fade(&mut face.color, *opacity));
        }
    }
    if painted != 0 {
        losses.push(F3dLossCode::BodyDisplayAssumed.note(format!(
            "The opacity of a body is assumed to apply to the colours of its {painted} painted face(s) (DR-4238)."
        )));
    }
    let mut colorless = 0_usize;
    for body in &mut ir.geometry.bodies {
        if let Some(opacity) = opacities.get(&body.id) {
            colorless += usize::from(!fade(&mut body.color, *opacity));
        }
    }
    if transparent != 0 {
        losses.push(F3dLossCode::BodyDisplayAssumed.note(format!(
            "The opacity of a body is assumed to multiply the alpha of {transparent} body or face colour(s) that are transparent themselves (DR-4238)."
        )));
    }
    if colorless != 0 {
        losses.push(F3dLossCode::BodyOpacityNative.note(format!(
            "{colorless} translucent body or bodies have no display colour to hold their opacity; it is retained natively."
        )));
    }
    losses
}

fn apply_appearance_base_colors(ir: &mut CadIr) {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let colors = ir
        .model
        .appearances
        .iter()
        .filter_map(|appearance| Some((&appearance.id, appearance.base_color?)))
        .collect::<std::collections::HashMap<_, _>>();
    let mut body_colors = std::collections::HashMap::new();
    let mut face_colors = std::collections::HashMap::new();
    for binding in &ir.model.appearance_bindings {
        let Some(color) = colors.get(&binding.appearance).copied() else {
            continue;
        };
        match &binding.target.entity {
            AppearanceTarget::Body(id) => insert_appearance_color(&mut body_colors, id, color),
            AppearanceTarget::Face(id) => insert_appearance_color(&mut face_colors, id, color),
            _ => {}
        }
    }
    for body in &mut ir.geometry.bodies {
        if body.color.is_none() {
            body.color = body_colors.get(&body.id).copied().flatten();
        }
    }
    for face in &mut ir.geometry.faces {
        if face.color.is_none() {
            face.color = face_colors.get(&face.id).copied().flatten();
        }
    }
}

#[cfg(test)]
pub(crate) fn apply_body_presentation_names(
    ir: &mut CadIr,
    scan: &ContainerScan,
    body_bindings: &[crate::records::bodies::DesignBodyBinding],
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
    body_bindings: &[crate::records::bodies::DesignBodyBinding],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let mut bindings_by_owner = std::collections::HashMap::<
        (&str, u64),
        Vec<&crate::records::bodies::DesignBodyBinding>,
    >::new();
    for binding in body_bindings {
        bindings_by_owner
            .entry((binding.stream(), binding.entity_suffix))
            .or_default()
            .push(binding);
    }

    let mut body_names =
        std::collections::BTreeMap::<cadmpeg_ir::ids::BodyId, Option<String>>::new();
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
        match body_names.entry(body_id.clone()) {
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(Some(name.clone()));
            }
            std::collections::btree_map::Entry::Occupied(mut o) => {
                if let Some(existing) = o.get().as_deref() {
                    if existing != name {
                        losses.push(F3dLossCode::BodyDisplayNameAmbiguous.note(format!(
                            "Model body {body_id} receives conflicting presentation display names {existing:?} and {name:?}."
                        )));
                        o.insert(None);
                    }
                }
            }
        }
    }

    for body in &mut ir.geometry.bodies {
        if let Some(Some(name)) = body_names.get(&body.id) {
            if body.name.is_none() {
                body.name = Some(name.clone());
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
