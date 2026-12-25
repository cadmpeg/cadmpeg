// SPDX-License-Identifier: Apache-2.0
//! Semantic validation of the Fusion `f3d` native namespace.
//!
//! [`validate_native_charged`] loads the `f3d` native namespace from a decoded
//! [`CadIr`] and checks the settled byte frames and cross-record relationships
//! of every Fusion Design record family: body maps and bounds, parameter
//! scopes and their feature operands, sketch geometry and relations, dimension
//! loci, persistent identity links, and the ASM history graph. It returns the
//! [`Finding`] values in a fixed emission order; callers append them to the
//! generic IR validation report.

use crate::history_records::fast_map::{FastMap, FastSet};
use crate::{history, ids, native, records};
use assembly::{validate_component_occurrences, validate_joint_activations};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use construction_operands::{
    validate_construction_operand_groups, validate_construction_operand_identities,
    validate_unclosed_operand_groups,
};
use design_records::{
    validate_act, validate_body_bindings, validate_body_bounds, validate_configurations,
    validate_design_intent_failures, validate_feature_timelines, validate_inline_meshes,
    validate_mesh_features,
};
use dimensions::{
    validate_dimension_annotation_frames, validate_dimension_companion_recipes,
    validate_dimension_locus_groups, validate_dimension_locus_pairs,
    validate_dimension_null_locus_pairs, validate_dimension_presentation_frames,
    validate_dimension_recipe_records,
};
use edge_operands::{
    validate_edge_operands, validate_edge_treatment_groups, validate_edge_treatment_vertex_operands,
};
use extrude_selections::{
    validate_entity_selection_operands, validate_extrude_selection_group_members,
    validate_extrude_selection_groups, validate_extrude_selection_members,
};
use face_operands::{
    validate_face_group_member_resolution, validate_face_operands, validate_face_source_groups,
};
use fillets::{
    validate_fillet_operand_groups, validate_fillet_radius_groups, validate_fillet_sets,
};
use links::{validate_body_links, validate_history_graphs, validate_subentity_tags};
use operand_groups::{
    validate_body_recipe_operands, validate_edge_identity_operands, validate_operand_group_carriers,
};
use parameter_scopes::validate_parameter_scopes;
use parameters::{validate_parameter_companions, validate_parameter_owners, validate_parameters};
use path_features::validate_path_feature_operand_roles;
use sketches::{
    validate_entity_headers, validate_profile_curve_selection, validate_sketch_geometry_identities,
    validate_sketch_placements, validate_sketch_relation_owners, validate_sketch_relations,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use xref::validate_xref_placement_sources;

mod assembly;
mod construction_operands;
mod design_records;
mod edge_operands;
mod extrude_selections;
mod face_operands;
mod fillets;
mod links;
mod operand_groups;
mod parameter_scopes;
mod parameters;
mod path_features;
mod sketches;
mod work_geometry;

mod body_ownership;
mod chamfer_sets;
mod dimensions;
mod documents;
mod emboss;
mod extrude_operands;
mod images;
mod path_pattern;
mod sheet_metal_settings;
mod sketch_scope;
mod xref;

const EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E10: f64 = 1.0e-10;
const EPS_VALIDATE_VALIDATE_PARAMETER_SCOPES_E8: f64 = 1.0e-8;

/// Resolve the native design stream that owns a record `id`, defaulting to the
/// primary design stream when the id carries no stream qualifier.
fn design_stream(id: &str) -> &str {
    ids::native_stream(id).unwrap_or(ids::DEFAULT_STREAM)
}

/// The type table of the segment whose `BulkStream` is `stream`, in stored
/// order.
fn type_table<'a>(
    native: &'a native::F3dNative,
    stream: &str,
) -> Vec<&'a records::entity_header::SegmentType> {
    let segment = stream.strip_suffix("BulkStream.dat");
    let mut rows = native
        .design_types
        .iter()
        .filter(|row| design_stream(row.id()).strip_suffix("MetaStream.dat") == segment)
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.byte_offset);
    rows
}

/// The row of the type table `rows` that `class_tag` selects, where it
/// registers `entity`.
fn registered_row<'a>(
    rows: &[&'a records::entity_header::SegmentType],
    class_tag: &records::references::DesignClassTag,
    entity: u64,
) -> Option<&'a records::entity_header::SegmentType> {
    let row = *rows.get(class_tag.dynamic_ordinal()?)?;
    row.entities
        .values()
        .any(|registered| *registered == entity)
        .then_some(row)
}

/// Report whether a native `stream` scope contains the design `entry`, either
/// directly or below the definition key of an archive member.
fn design_stream_contains_entry(stream: &str, entry: &str) -> bool {
    ids::native_scope_matches(stream, entry)
}

/// The edge-recipe evidence that scope history binding reads from the
/// native namespace.
fn native_edge_recipe_faces(native: &native::F3dNative) -> history::edge_recipe_scope::Sources<'_> {
    history::edge_recipe_scope::Sources {
        operands: &native.design_edge_operands,
        recipes: &native.construction_recipes,
        tags: &native.persistent_subentity_tags,
    }
}

fn reload_native_arena<T: serde::de::DeserializeOwned>(
    decode: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    name: &str,
) -> Result<Vec<T>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Vec::new());
    };
    if !ir.fragment {
        return namespace
            .arena_as_for_decode(decode, name)
            .map_err(Into::into);
    }
    let mut records = Vec::new();
    for record in namespace.arena_iter_as_for_decode(decode, name) {
        match record {
            Ok(record) => records.push(record),
            Err(error) => {
                let error = CodecError::from(error);
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
            }
        }
    }
    Ok(records)
}

/// Read-only indexes over the loaded `f3d` native namespace, shared by the
/// per-family validators. Every map is derived purely from the namespace and
/// borrows it for the duration of a [`validate_native`] call.
struct Ctx<'a, 'd> {
    decode: &'a DecodeContext<'d>,
    token: NativeToken,
    indexes: std::sync::Arc<Indexes<'a>>,
}

impl<'a> std::ops::Deref for Ctx<'a, '_> {
    type Target = Indexes<'a>;
    fn deref(&self) -> &Self::Target {
        &self.indexes
    }
}

struct Indexes<'a> {
    /// The ASM histories of each document.
    documents: documents::DocumentHistories<'a>,
    recipe_tags: crate::design::decode::dimension_frames::RecipeTags<'a>,
    /// The decoded document, for model-side body, face, and edge identity.
    ir: &'a CadIr,
    /// The loaded native namespace.
    native: &'a native::F3dNative,
    /// Design record headers keyed by `(stream, record_index)`.
    records_by_index: HashMap<(&'a str, u32), &'a records::decal::DesignRecordHeader>,
    /// Construction recipes keyed by recipe id.
    recipes_by_id: FastMap<&'a str, &'a records::recipes::ConstructionRecipe>,
    /// Parameters keyed by `(stream, record_index)`.
    parameters_by_index: FastMap<(&'a str, u32), &'a records::parameters::DesignParameter>,
    /// Parameter owners keyed by `(stream, record_index)`.
    owners_by_index: FastMap<(&'a str, u32), &'a records::parameters::DesignParameterOwner>,
    /// Parameter companions keyed by `(stream, record_index)`.
    companions_by_index: FastMap<(&'a str, u32), &'a records::parameters::DesignParameterCompanion>,
    /// Parameter scopes keyed by `(stream, record_index)`.
    scopes_by_index: FastMap<(&'a str, u32), &'a records::feature::scope::DesignParameterScope>,
    /// The scopes that the identities of datum entities name.
    entity_scopes: crate::design::datum::entity_scopes::EntityScopes,
    /// Entity headers keyed by `(stream, entity_suffix)`.
    entities_by_suffix: FastMap<(&'a str, u64), &'a records::entity_header::DesignEntityHeader>,
    /// Sketch geometry record indices keyed by `(stream, record_index)`.
    sketch_geometry_indices: FastSet<(&'a str, u32)>,
    /// Sketch placements keyed by `(stream, scope_record_index)`.
    placements_by_scope:
        FastMap<(&'a str, u32), &'a records::sketch_placement::DesignSketchPlacement>,
    /// Extrude selection groups keyed by `(stream, record_index)`.
    groups_by_index: FastMap<
        (&'a str, u32),
        &'a records::topology::extrude_selection::DesignExtrudeSelectionGroup,
    >,
    /// Construction operand groups keyed by `(stream, record_index)`.
    operand_groups_by_index: FastMap<
        (&'a str, u32),
        &'a records::topology::construction::DesignConstructionOperandGroup,
    >,
    /// Extrude selection members keyed by `(stream, group_record_index, ordinal)`.
    members_by_slot: FastMap<
        (&'a str, u32, u32),
        &'a records::topology::extrude_selection::DesignExtrudeSelectionMember,
    >,
    /// Sketch owner entity ids keyed by `(stream, suffix)`.
    sketch_owner_ids: FastMap<(&'a str, u32), &'a str>,
}

fn push_constant_finding(
    findings: &mut Vec<Finding>,
    check: Check,
    message: &'static str,
    entity: Option<String>,
) {
    findings.push(Finding {
        related: Vec::new(),
        check,
        rule: cadmpeg_ir::rule_name!("f3d/validate.native-constant"),
        severity: Severity::Error,
        message: message.into(),
        entity,
    });
}

/// Report an unread selection operand: an operand whose stored frame conforms
/// to its format but whose members the decoder does not type, or a
/// construction operand group whose frame does not close. The finding does
/// not refuse the document.
fn push_unread_operand_finding(
    findings: &mut Vec<Finding>,
    check: Check,
    message: &'static str,
    entity: Option<String>,
) {
    findings.push(Finding {
        related: Vec::new(),
        check,
        rule: cadmpeg_ir::rule_name!("f3d/validate.operand-unread"),
        severity: Severity::Warning,
        message: message.into(),
        entity,
    });
}

impl<'a, 'd> Ctx<'a, 'd> {
    /// Build every shared index over `native` up front. All builds are pure and
    /// emit no findings, so their eager construction does not affect the
    /// observable finding order.
    #[cfg(test)]
    fn new(
        ir: &'a CadIr,
        native: &'a native::F3dNative,
        decode: &'a DecodeContext<'d>,
        token: NativeToken,
    ) -> Self {
        Self::build(ir, native, decode, token, false)
    }

    fn build(
        ir: &'a CadIr,
        native: &'a native::F3dNative,
        decode: &'a DecodeContext<'d>,
        token: NativeToken,
        compacted_only: bool,
    ) -> Self {
        let records_by_index = native
            .design_record_headers
            .iter()
            .map(|record| ((design_stream(&record.id), record.record_index), record))
            .collect::<std::collections::HashMap<_, _>>();
        let recipes_by_id = if compacted_only {
            FastMap::default()
        } else {
            native
                .construction_recipes
                .iter()
                .map(|recipe| (recipe.id.as_str(), recipe))
                .collect::<FastMap<_, _>>()
        };
        let parameters_by_index = native
            .design_parameters
            .iter()
            .map(|parameter| {
                (
                    (design_stream(&parameter.id), parameter.record_index),
                    parameter,
                )
            })
            .collect::<FastMap<_, _>>();
        let owners_by_index = native
            .design_parameter_owners
            .iter()
            .map(|owner| ((design_stream(owner.id()), owner.record_index()), owner))
            .collect::<FastMap<_, _>>();
        let companions_by_index = native
            .design_parameter_companions
            .iter()
            .map(|companion| {
                (
                    (design_stream(companion.id()), companion.record_index()),
                    companion,
                )
            })
            .collect::<FastMap<_, _>>();
        let scopes_by_index = native
            .design_parameter_scopes
            .iter()
            .map(|scope| ((design_stream(&scope.id), scope.record_index), scope))
            .collect::<FastMap<_, _>>();
        let entities_by_suffix = if compacted_only {
            FastMap::default()
        } else {
            native
                .design_entity_headers
                .iter()
                .map(|entity| {
                    (
                        (design_stream(&entity.id), entity.entity_id.suffix()),
                        entity,
                    )
                })
                .collect::<FastMap<_, _>>()
        };
        let sketch_geometry_indices = if compacted_only {
            FastSet::default()
        } else {
            native
                .sketch_points
                .iter()
                .map(|point| (design_stream(&point.id), point.record_index))
                .chain(
                    native
                        .sketch_curve_identities
                        .iter()
                        .map(|curve| (design_stream(&curve.id), curve.record_index)),
                )
                .collect::<FastSet<_>>()
        };
        let placements_by_scope = native
            .design_sketch_placements
            .iter()
            .filter_map(|placement| {
                Some((
                    (design_stream(&placement.id), placement.scope_record_index?),
                    placement,
                ))
            })
            .collect::<FastMap<_, _>>();
        let groups_by_index = if compacted_only {
            FastMap::default()
        } else {
            native
                .design_extrude_selection_groups
                .iter()
                .map(|group| ((design_stream(&group.id), group.record_index), group))
                .collect::<FastMap<_, _>>()
        };
        let operand_groups_by_index = if compacted_only {
            FastMap::default()
        } else {
            native
                .design_construction_operand_groups
                .iter()
                .map(|group| ((design_stream(&group.id), group.record_index), group))
                .collect::<FastMap<_, _>>()
        };
        let members_by_slot = if compacted_only {
            FastMap::default()
        } else {
            native
                .design_extrude_selection_members
                .iter()
                .map(|member| {
                    (
                        (
                            design_stream(&member.id),
                            member.group_record_index,
                            member.group_member_ordinal,
                        ),
                        member,
                    )
                })
                .collect::<FastMap<_, _>>()
        };
        let sketch_owner_ids = native
            .design_entity_headers
            .iter()
            .filter(|header| header.in_sketch_module())
            .filter_map(|header| {
                Some((
                    (
                        design_stream(&header.id),
                        u32::try_from(header.entity_id.suffix()).ok()?,
                    ),
                    header.entity_id.as_str(),
                ))
            })
            .collect::<FastMap<_, _>>();
        let documents = if compacted_only {
            documents::DocumentHistories::empty()
        } else {
            documents::DocumentHistories::new(&native.asm_histories)
        };
        let recipe_tags = if compacted_only {
            crate::design::decode::dimension_frames::RecipeTags::new(&[])
        } else {
            crate::design::decode::dimension_frames::RecipeTags::new(
                &native.persistent_subentity_tags,
            )
        };
        Ctx {
            decode,
            token,
            indexes: std::sync::Arc::new(Indexes {
                documents,
                recipe_tags,
                ir,
                native,
                records_by_index,
                recipes_by_id,
                parameters_by_index,
                owners_by_index,
                companions_by_index,
                scopes_by_index,
                entity_scopes: crate::design::datum::entity_scopes::EntityScopes::new(
                    &native.design_parameter_scopes,
                ),
                entities_by_suffix,
                sketch_geometry_indices,
                placements_by_scope,
                groups_by_index,
                operand_groups_by_index,
                members_by_slot,
                sketch_owner_ids,
            }),
        }
    }

    /// Whether the document holds the design-intent records and the record
    /// headers they read. A decode whose scope excludes design stops before
    /// them, and a contained design-intent failure drops them, so in either
    /// case the stored scopes and owners carry no design-intent bindings.
    fn holds_design_intent(&self) -> bool {
        self.ir.scope().design && self.native.design_intent_failures.is_empty()
    }
}

pub(crate) fn has_retained_source_image(source: Option<&cadmpeg_ir::SourceFidelity>) -> bool {
    let Some(source) = source else {
        return false;
    };
    source
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .is_some_and(|record| record.data().is_some())
        || source.retained_records().iter().any(|(id, record)| {
            record.data().is_some()
                && id
                    .as_str()
                    .strip_prefix("f3d:")
                    .is_some_and(|rest| rest.ends_with("@file:source-image#0"))
        })
}

fn has_compacted_member(namespace: &cadmpeg_ir::NativeNamespace) -> bool {
    fn member_key(id: &str) -> Option<&str> {
        id.strip_prefix("f3d:")
            .and_then(|rest| rest.split_once('@').map(|(key, _)| key))
    }
    let mut all_members = crate::history_records::fast_map::FastSet::default();
    let mut full_members = crate::history_records::fast_map::FastSet::default();
    for (arena, records) in namespace.arenas() {
        let never_linked = native::F3dNative::is_never_linked_source_backed(arena.as_str())
            && !native::F3dNative::is_standalone_only_source_backed(arena.as_str());
        for record in records {
            if let Some(key) = member_key(record.id()) {
                all_members.insert(key);
                if never_linked {
                    full_members.insert(key);
                }
            }
        }
    }
    full_members.len() < all_members.len()
}

/// Validate the `f3d` native namespace of `ir` without a retained source image.
#[cfg(test)]
pub(crate) fn validate_native(
    decode: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Vec<Finding>, CodecError> {
    validate_native_with_source(
        decode,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        ir,
        None,
    )
}

/// Validate the `f3d` native namespace of `ir` against its decoded IR.
/// Cross-arena checks that require omitted source-backed arenas are skipped
/// only when `source` actually retains inline source-image bytes.
pub(crate) fn validate_native_with_source(
    decode: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    source: Option<&cadmpeg_ir::SourceFidelity>,
) -> Result<Vec<Finding>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Vec::new());
    };
    let may_omit_arenas =
        native::F3dNative::is_namespace_compacted(namespace) || has_compacted_member(namespace);
    let compacted_with_source =
        !ir.fragment && has_retained_source_image(source) && may_omit_arenas;
    let loaded = if ir.fragment {
        native::F3dNative::load_fragment(decode, namespace)
    } else if compacted_with_source {
        native::F3dNative::load_for_compacted_validation(decode, namespace)
            .map(|native| (native, Vec::new()))
    } else {
        native::F3dNative::load_with_options(decode, namespace, may_omit_arenas)
            .map(|native| (native, Vec::new()))
    };
    let (native, skipped) = match loaded {
        Ok(native) => native,
        Err(error) => {
            return Ok(vec![error.into_finding(
                cadmpeg_ir::rule_name!("f3d/validate.fusion-native-namespace-does-not-match"),
                "Fusion native namespace does not match the expected arena shape",
            )?]);
        }
    };
    let mut findings = validate_loaded(decode, token, ir, &native, compacted_with_source)?;
    findings.extend(skipped.into_iter().map(|reason| Finding {
        rule: cadmpeg_ir::rule_name!("f3d/validate.skipped-native-arena-row"),
        check: Check::FragmentSkipped,
        severity: Severity::Info,
        entity: None,
        related: Vec::new(),
        message: format!("skipped native arena row: {reason}"),
    }));
    Ok(findings)
}

fn validate_loaded(
    decode: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    native: &native::F3dNative,
    compacted_with_source: bool,
) -> Result<Vec<Finding>, CodecError> {
    type Group<'a> = &'a (dyn Fn(&Ctx, &mut Vec<Finding>) -> Result<(), CodecError> + Sync);
    let ctx = Ctx::build(ir, native, decode, token, compacted_with_source);
    let mut findings = if compacted_with_source {
        Vec::new()
    } else {
        let mut findings = crate::scene::validate(&native.display_poses, &ir.model);
        for operation in &native.cam_operations {
            if !native
                .cam_setups
                .iter()
                .any(|setup| setup.id == operation.setup)
            {
                push_constant_finding(
                    &mut findings,
                    Check::NativeLinks,
                    "CAM operation names no native setup",
                    Some(operation.id.to_string()),
                );
            }
            if operation
                .tool
                .as_ref()
                .is_some_and(|id| !native.cam_tools.iter().any(|tool| tool.id == *id))
            {
                push_constant_finding(
                    &mut findings,
                    Check::NativeLinks,
                    "CAM operation names no native tool",
                    Some(operation.id.to_string()),
                );
            }
        }
        findings
    };

    let mut expected_face_operands = if compacted_with_source {
        Vec::new()
    } else if ir.fragment {
        reload_native_arena(decode, token, ir, "design_face_operands")?
    } else {
        native.design_face_operands.clone()
    };
    let scope_histories = if compacted_with_source {
        HashMap::new()
    } else {
        let scope_histories = ctx.documents.scope_histories(native);
        expected_face_operands = ctx.documents.bind(
            expected_face_operands,
            |operand| &operand.id,
            |operands, histories| {
                // discarded-value: the decoder reported these losses when it bound the operands.
                let _ = history::face_operand_history::bind_face_operand_history_candidates(
                    decode,
                    operands,
                    &native.design_parameter_scopes,
                    &native.design_construction_operand_groups,
                    &native.construction_recipes,
                    history::binding_histories::BindingHistories::Shared(histories),
                    &scope_histories,
                )?;
                Ok::<_, CodecError>(())
            },
        )?;
        scope_histories
    };
    let surviving_groups: &[Group<'_>] = &[
        &|ctx, findings| {
            validate_configurations(ctx, findings);
            validate_design_intent_failures(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_face_source_groups(ctx, findings);
            validate_parameter_owners(ctx, findings);
            validate_parameter_companions(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_parameters(ctx, findings);
            validate_entity_headers(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_sketch_geometry_identities(ctx, findings);
            validate_sketch_relation_owners(ctx, findings);
            validate_sketch_relations(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_body_links(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_subentity_tags(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_history_graphs(ctx, findings);
            Ok(())
        },
    ];
    let full_only_groups: &[Group<'_>] = &[
        &|ctx, findings| {
            validate_act(ctx, findings)?;
            validate_body_bindings(ctx, findings)?;
            Ok(())
        },
        &|ctx, findings| {
            validate_body_bounds(ctx, findings);
            images::validate_canvas_images(ctx, findings);
            images::validate_decal_images(ctx, findings);
            validate_mesh_features(ctx, findings);
            validate_inline_meshes(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            validate_component_occurrences(ctx, findings);
            validate_joint_activations(ctx, findings);
            validate_xref_placement_sources(ctx, findings)?;
            validate_feature_timelines(ctx, findings)?;
            Ok(())
        },
        &|ctx, findings| {
            validate_parameter_scopes(ctx, findings)?;
            Ok(())
        },
        &|ctx, findings| {
            emboss::validate(ctx, findings);
            sheet_metal_settings::validate(ctx, findings);
            path_pattern::validate(ctx, findings);
            validate_extrude_selection_groups(ctx, findings);
            validate_construction_operand_groups(ctx, findings);
            validate_unclosed_operand_groups(ctx, findings);
            validate_path_feature_operand_roles(ctx, findings);
            extrude_operands::validate_extrude_parameter_operands(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            let mut fillet_radius_group_records = validate_fillet_sets(ctx, findings);
            chamfer_sets::validate(ctx, findings);
            fillet_radius_group_records.extend(validate_fillet_radius_groups(ctx, findings));
            validate_fillet_operand_groups(ctx, findings, &fillet_radius_group_records);
            Ok(())
        },
        &|ctx, findings| {
            let operand_identity_groups = validate_construction_operand_identities(ctx, findings);
            let edge_identity_records = validate_edge_identity_operands(
                ctx,
                findings,
                &expected_face_operands,
                &scope_histories,
            )?;
            let body_recipe_operand_records =
                validate_body_recipe_operands(ctx.decode, ctx, findings)?;
            let edge_operand_records = validate_edge_operands(ctx, findings, &scope_histories)?;
            let edge_treatment_vertex_records =
                validate_edge_treatment_vertex_operands(ctx, findings, &scope_histories)?;
            validate_operand_group_carriers(
                ctx,
                findings,
                &operand_identity_groups,
                &edge_identity_records,
                &body_recipe_operand_records,
                &edge_operand_records,
                &edge_treatment_vertex_records,
            );
            validate_extrude_selection_members(ctx, findings);
            validate_entity_selection_operands(ctx, findings);
            for selection in &native.design_profile_curve_selections {
                validate_profile_curve_selection(selection, findings);
            }
            validate_extrude_selection_group_members(ctx, findings);
            validate_edge_treatment_groups(
                ctx,
                findings,
                &edge_operand_records,
                &edge_identity_records,
                &edge_treatment_vertex_records,
            );
            Ok(())
        },
        &|ctx, findings| {
            let decoded_profile_face_groups = native
                .design_face_operands
                .iter()
                .filter_map(|operand| {
                    Some((design_stream(&operand.id), operand.group_record_index()?))
                })
                .collect::<std::collections::HashSet<_>>();
            let face_group_members =
                native
                    .design_construction_operand_groups
                    .iter()
                    .filter(|group| {
                        group.extrude_role().is_some_and(|role| {
                matches!(
                    role,
                    records::topology::extrude_selection::DesignExtrudeOperandRole::Faces(_)
                )
            }) || (group.extrude_role()
                == Some(records::topology::extrude_selection::DesignExtrudeOperandRole::Profile)
                && decoded_profile_face_groups
                    .contains(&(design_stream(&group.id), group.record_index)))
                    })
                    .flat_map(|group| {
                        let native_stream = design_stream(&group.id);
                        group
                            .members()
                            .iter()
                            .map(|member| &member.value)
                            .map(move |member| (native_stream, group.scope_record_index, *member))
                    })
                    .collect::<BTreeSet<_>>();
            let face_operand_records =
                validate_face_operands(ctx, findings, &expected_face_operands)?;
            // A one-member termination group whose member is not a face operand is
            // resolved by the construction operand identity that the group owns.
            let identity_group_members = native
                .design_construction_operand_groups
                .iter()
                .filter(|group| {
                    let stream = design_stream(&group.id);
                    group.members().len() == 1
                        && group.extrude_role().is_some_and(|role| {
                            matches!(
                        role,
                        records::topology::extrude_selection::DesignExtrudeOperandRole::Faces(_)
                    )
                        })
                        && native
                            .design_construction_operand_identities
                            .iter()
                            .any(|identity| {
                                design_stream(&identity.id) == stream
                                    && identity.group_record_index == group.record_index
                            })
                })
                .flat_map(|group| {
                    let stream = design_stream(&group.id);
                    group
                        .members()
                        .iter()
                        .map(move |member| (stream, group.scope_record_index, member.value))
                })
                .collect::<HashSet<_>>();
            validate_face_group_member_resolution(
                findings,
                face_group_members,
                &face_operand_records,
                &identity_group_members,
                &native.design_entity_selection_operands,
                &native.design_parameter_scopes,
            );
            Ok(())
        },
        &|ctx, findings| {
            validate_sketch_placements(ctx, findings);
            Ok(())
        },
        &|ctx, findings| {
            let dimension_recipe_ids = validate_dimension_recipe_records(ctx, findings);
            validate_dimension_companion_recipes(ctx, findings, &dimension_recipe_ids);
            let locus_pair_companions = validate_dimension_locus_pairs(ctx, findings);
            validate_dimension_annotation_frames(ctx, findings);
            validate_dimension_presentation_frames(ctx, findings);
            let locus_group_companions = validate_dimension_locus_groups(ctx, findings);
            validate_dimension_null_locus_pairs(
                ctx,
                findings,
                &locus_pair_companions,
                &locus_group_companions,
            );
            Ok(())
        },
    ];
    let mut groups: Vec<Group<'_>> = surviving_groups.to_vec();
    if !compacted_with_source {
        groups.extend_from_slice(full_only_groups);
    }
    let schedule = Schedule::at_once(cadmpeg_core::parallelism()).when(!ir.fragment);
    let found = decode.try_map_ordered_with(schedule, &groups, |decode, group| {
        let ctx = Ctx {
            decode,
            token,
            indexes: std::sync::Arc::clone(&ctx.indexes),
        };
        let mut findings = Vec::new();
        group(&ctx, &mut findings)?;
        Ok::<_, CodecError>(findings)
    })?;
    findings.extend(found.into_iter().flatten());
    Ok(findings)
}

#[cfg(test)]
mod tests;
