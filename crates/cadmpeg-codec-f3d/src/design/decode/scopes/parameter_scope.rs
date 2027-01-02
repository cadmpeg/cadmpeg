// SPDX-License-Identifier: Apache-2.0
//! Decode parameter scopes and parse one scope payload.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod family;

pub(crate) fn scan_kind(
    guid: &str,
) -> Option<cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind> {
    family::from_type_guid(guid)
}

use crate::design::decode::operands::work_constructions::{stream_registrations, Registrations};
use crate::metastream::exact_indexed_header_at;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::bytes::local_reference_len;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::{zeros_in, Utf16Controls};
use cadmpeg_f3d_native::records::identity::{located_references_at, Located};

use super::assembly_alignment::exact_assembly_alignment_with_types;
use super::axial_assembly::bind_axial_assembly_operand_targets;
use super::axial_assembly::bind_joint_origin_frames_from_assemblies;
use super::axial_assembly::fill_identity_joint_origins;
use super::base_feature::{
    exact_base_feature_construction, timeline_body_owners, timeline_owned_base_feature,
    TimelineBodyOwner,
};
use super::chamfer_set::{chamfer_statement, ChamferVersions};
use super::coil::bind_coil_extent_from_parameters;
use super::coil::exact_coil_discriminators;
use super::coil::exact_coil_placement;
use super::coil::exact_scope_coil_transform;
use super::combine::{exact_combine_operation, ListForm};
use super::component_constructions::bind_component_pattern_occurrences;
use super::component_constructions::component_insert_construction;
use super::component_constructions::exact_copy_paste_component_operation;
use super::copy_paste_bodies::exact_copy_paste_bodies_operation;
use super::derived_instance;
use super::direct_face::exact_direct_face_operation;
use super::direct_face::exact_modify_operation;
use super::direct_face::exact_move_face_operation;
use super::direct_face::exact_move_operation;
use super::direct_face::exact_scale_operation;
use super::direct_face::marked_move_transform_loss;
use super::direct_face::move_transform_prefix_losses;
use super::direct_face::move_transform_references_loss;
use super::draft::{earlier_draft_control_loss, exact_draft_operation_with_owners};
use super::emboss::exact_emboss_construction;
use super::extrude::place_words::exact_extrude_target_words;
use super::extrude::side_controls::exact_extrude_side_controls;
use super::extrude::walls::{
    exact_extrude_walls, flagged_wall_block_loss, stores_wall_block, withhold_absent_walls,
};
use super::extrude::{exact_extrude_prologue_with_canonical_length, exact_typed_extrude_prologue};
use super::fillet_set::fillet_set_list;
use super::fixed_parameters::exact_fixed_extrude_parameters;
use super::fixed_parameters::exact_fixed_fillet_parameters;
use super::full_round::full_round_list;
use super::hole::exact_hole_construction;
use super::path_feature::{
    exact_path_feature_construction, loft_lists_loss, loft_settings_loss, loft_version_losses,
    marker_one_revolve_assumed_length, referenced_revolve_reference_loss,
};
use super::pattern::exact_circular_pattern_construction_with_owners;
use super::pattern::exact_rectangular_pattern_construction;
use super::point_data::exact_work_point_construction;
use super::replace_face::exact_replace_face_operation;
use super::sheet_metal::exact_base_flange_operation;
use super::sheet_metal::exact_edge_flange_operation;
use super::sheet_metal::flange_side;
use super::sheet_metal::hem::{bind_hem_operation_from_parameters, HEM_GUID};
use super::solid_primitive::exact_solid_primitive;
use super::surface_ruled::exact_ruled_surface_operation;
use super::surfaces::exact_surface_extend_operation;
use super::surfaces::exact_surface_offset_operation;
use super::surfaces::exact_surface_stitch_operation;
use super::surfaces::exact_surface_untrim_operation;
use super::surfaces::surface_extend_loss;
use super::thicken_shell::exact_thicken_operation;
use super::thread::{
    exact_thread_construction, thread_construction_loss, thread_full_length_loss,
    thread_modeled_entries_loss, thread_modeled_flag_loss,
};
use super::work_geometry::{
    direct_joint_origin_frame, exact_joint_origin_frame, exact_work_plane_frame,
    ScopePlacementFrame,
};
use crate::container::ContainerScan;
use crate::design::decode::assembly::exact_legacy_as_built_421_operands;
use crate::design::decode::body_consumers::{removals_of_moved_bodies, EXTRUDE_TYPE_GUID};
use crate::design::decode::canvas::typed_canvas_reference;
use crate::design::decode::item_tail::{self, ClosingForm as ItemClosingForm};
use crate::design::decode::operands::construction_groups::RecordFrame;
use crate::design::decode::text::design_record_id;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::layout::canvas_scope_tail_98 as canvas_tail;
use crate::layout::canvas_scope_typed_tail as typed_canvas_tail;
use crate::layout::marked_reciprocal_hole_tail_end as marked_tail_end;
use crate::layout::named_parameter_scope_tail as named_tail;
use crate::layout::reciprocal_hole_tail as hole_tail;
use crate::layout::typed_reference_parameter_scope_tail as typed_tail;
use crate::loss::named_records::NamedRecords;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::ids;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::scope_layout::{
    common_scope_tail_length, fixed_tail_previous_history_offset,
    typed_scope_previous_history_offset, OptionalTailReference, OrdinaryRigidGroupTail,
    RigidGroupLayout, PASTE_OWNED_TAIL_LENGTH, TYPED_CLOSING_REFERENCE_EXTRA,
};
use cadmpeg_f3d_native::records::feature::{
    assembly, coil, direct_face, scope, scope::DesignParameterScope,
};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PrereqMode {
    GeometryOnly,
    NonHistoryDesign,
    #[default]
    FullDesign,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ParameterScopeSources<'a> {
    pub(crate) entities: &'a [cadmpeg_f3d_native::records::entity_header::DesignEntityHeader],
    pub(crate) types: &'a [cadmpeg_f3d_native::records::entity_header::SegmentType],
    pub(crate) parameters: &'a [cadmpeg_f3d_native::records::parameters::DesignParameter],
    pub(crate) parameter_owners:
        &'a [cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
    pub(crate) component_occurrences:
        &'a [cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence],
    pub(crate) recipes: &'a [cadmpeg_f3d_native::records::recipes::ConstructionRecipe],
    pub(crate) sheet_metal_settings:
        &'a [cadmpeg_f3d_native::records::sheet_metal_settings::DesignSheetMetalSettings],
}

#[derive(Debug, Default)]
pub(crate) struct DecodedParameterScopes {
    pub(crate) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    pub(crate) scopes: Vec<DesignParameterScope>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) work_plane_inferred_axes: HashMap<String, (u64, [u8; 2])>,
}

#[cfg(test)]
pub(crate) fn decode_parameter_scopes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
) -> Result<DecodedParameterScopes, CodecError> {
    decode_parameter_scopes_with_mode(ctx, scan, sources, PrereqMode::FullDesign)
}

pub(crate) fn decode_parameter_scopes_with_mode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
    mode: PrereqMode,
) -> Result<DecodedParameterScopes, CodecError> {
    let mut given_up = Vec::new();
    let mut out = Vec::new();
    let mut losses = Vec::new();
    let mut work_plane_inferred_axes = HashMap::new();
    let entries = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        .collect::<Vec<_>>();
    let parts = ctx.try_map_ordered_with(
        Schedule::at_once(cadmpeg_core::parallelism()),
        &entries,
        |ctx, entry| read_streams(ctx, scan, sources, mode, std::slice::from_ref(entry)),
    )?;
    let mut waiting = Vec::new();
    for (entry, part) in entries.iter().zip(parts) {
        let StreamScopes {
            decoded,
            open_paths,
        } = part;
        given_up.extend(decoded.given_up);
        let first = out.len();
        out.extend(decoded.scopes);
        losses.extend(decoded.losses);
        work_plane_inferred_axes.extend(decoded.work_plane_inferred_axes);
        waiting.push((entry, first..out.len(), open_paths));
    }
    for (entry, range, open_paths) in waiting {
        join_position_paths(
            ctx,
            scan,
            sources,
            entry,
            &mut out[range],
            open_paths,
            &mut losses,
        );
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    for scope in out.iter().filter(|scope| {
        scope.kind() == scope::DesignFeatureKind::Align && scope.move_operation().is_none()
    }) {
        losses.push(super::align::align_native_loss(
            scope,
            scope.align_envelope(),
        ));
    }
    Ok(DecodedParameterScopes {
        given_up: cadmpeg_ir::unknown::part::GivenUpPart::coalesce(given_up)?,
        scopes: out,
        losses,
        work_plane_inferred_axes,
    })
}

fn should_keep_scope(
    mode: PrereqMode,
    kind: &scope::DesignFeatureKind,
    record_index: u32,
    owner_targets: &HashSet<u32>,
) -> bool {
    use scope::DesignFeatureKind as Kind;
    match mode {
        PrereqMode::FullDesign => true,
        PrereqMode::GeometryOnly => matches!(
            kind,
            Kind::ComponentInsert
                | Kind::Assemble
                | Kind::AsBuilt
                | Kind::CopyPaste
                | Kind::DerivedInstance
                | Kind::RPattern
                | Kind::RectangularPattern
                | Kind::Canvas
                | Kind::Decal
        ),
        PrereqMode::NonHistoryDesign => {
            owner_targets.contains(&record_index)
                || matches!(
                    kind,
                    Kind::ComponentInsert
                        | Kind::Assemble
                        | Kind::AsBuilt
                        | Kind::CopyPaste
                        | Kind::DerivedInstance
                        | Kind::RPattern
                        | Kind::RectangularPattern
                        | Kind::Canvas
                        | Kind::Decal
                        | Kind::JointOrigin
                        | Kind::CoordinateSystem
                        | Kind::MotionLink
                        | Kind::GeometricRelationship
                        | Kind::WorkAxis
                )
        }
    }
}

struct StreamScopeContext<'a> {
    scan: &'a ContainerScan<'a>,
    entry_name: &'a str,
    stream_view: cadmpeg_core::decode::View<'a>,
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    stream_types: &'a crate::design::decode::meta::StreamTypes<'a>,
    registrations: &'a Registrations<'a>,
    class_types: &'a HashMap<u32, &'a cadmpeg_f3d_native::records::entity_header::SegmentType>,
    operation_base: Option<u32>,
    axis_classes: &'a HashMap<u32, (&'a str, u32)>,
    chamfer_versions: ChamferVersions,
    body_owners: &'a HashMap<u32, Vec<TimelineBodyOwner>>,
    /// The scope records that a copy-paste owner names.
    kept_copies: &'a HashSet<u32>,
    /// The entity headers of the Sketch module in this stream.
    sketch_entities: &'a [&'a cadmpeg_f3d_native::records::entity_header::DesignEntityHeader],
    split_face_frames: &'a [crate::design::decode::meta::DesignPrimaryFrame<'a>],
    paste_nodes: &'a super::base_feature::PasteNodes,
    mesh_scope_ranges: &'a HashMap<u64, (usize, usize)>,
    placement_owners:
        &'a std::sync::OnceLock<Vec<cadmpeg_f3d_native::records::parameters::DesignParameterOwner>>,
    joint_claims: &'a std::sync::OnceLock<super::assembly_v3::separate_joint::JointClaims>,
    sources: &'a ParameterScopeSources<'a>,
    mode: PrereqMode,
    owner_targets: &'a HashSet<u32>,
}

#[derive(Default)]
struct HeaderChunkOutput {
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    scopes: Vec<DesignParameterScope>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    work_plane_inferred_axes: HashMap<String, (u64, [u8; 2])>,
    direct_joint_origin_offsets: HashSet<u64>,
    identity_joint_origins: HashMap<u64, scope::DesignJointOriginTransform>,
    open_paths: HashMap<String, super::position::OpenPaths>,
}

/// The scopes of one stream, and the Position paths, by scope, that wait until
/// the scopes of every stream are read.
struct StreamScopes {
    decoded: DecodedParameterScopes,
    open_paths: HashMap<String, super::position::OpenPaths>,
}

fn read_streams(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
    mode: PrereqMode,
    entries: &[&cadmpeg_core::ContainerEntry],
) -> Result<StreamScopes, CodecError> {
    let ParameterScopeSources {
        types,
        parameter_owners,
        ..
    } = *sources;
    let mut given_up = Vec::new();
    let mut out = Vec::new();
    let mut losses = Vec::new();
    let mut work_plane_inferred_axes = HashMap::new();
    let mut open_paths = HashMap::new();
    let full_history_payloads = mode == PrereqMode::FullDesign;
    for &entry in entries {
        let stream_scope_start = out.len();
        let stream_view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {} not found", entry.name)))?;
        let bytes = stream_view.window();
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let owner_targets = if mode == PrereqMode::NonHistoryDesign {
            parameter_owners
                .iter()
                .filter(|owner| native_stream(owner.id()) == Some(stream.as_str()))
                .map(cadmpeg_f3d_native::records::parameters::DesignParameterOwner::scope_record_index)
                .collect::<HashSet<_>>()
        } else {
            HashSet::new()
        };
        let records = IndexedRecordOffsets::build(bytes);
        let stream_types = crate::design::decode::meta::stream_types_by_entity(types, &entry.name);
        let registrations = stream_registrations(types, &entry.name);
        let class_types =
            crate::design::decode::meta::stream_types_by_class_tag(types, &entry.name);
        let axis_classes = class_types
            .iter()
            .map(|(code, row)| (*code, (row.type_guid.as_str(), row.version)))
            .collect::<HashMap<_, _>>();
        let body_owners = if full_history_payloads {
            timeline_body_owners(
                bytes,
                &records,
                crate::design::decode::meta::bulk_stream_types(types, &entry.name),
            )
        } else {
            HashMap::new()
        };
        let needs_browser_metadata = full_history_payloads
            && body_owners
                .values()
                .flatten()
                .any(TimelineBodyOwner::pastes);
        let moves_bodies = body_owners
            .values()
            .flatten()
            .any(|owner| owner.pastes() && !owner.keeps_sources());
        let metadata = if full_history_payloads
            && (needs_browser_metadata
                || class_types.values().any(|row| {
                    row.is_type(
                    cadmpeg_f3d_native::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID,
                )
                })) {
            crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)
                .ok()
                .flatten()
        } else {
            None
        };
        let split_face_frames = metadata
            .as_ref()
            .and_then(|metadata| {
                crate::design::decode::meta::scan_unambiguous_design_primary_frames(
                    scan,
                    &entry.name,
                    metadata,
                )
                .ok()
            })
            .unwrap_or_default();
        let paste_metadata = metadata.as_ref().filter(|_| needs_browser_metadata);
        let paste_nodes = super::base_feature::PasteNodes {
            placed: if body_owners
                .values()
                .flatten()
                .all(TimelineBodyOwner::pastes)
            {
                HashMap::new()
            } else {
                super::base_feature::placed_bodies(
                    bytes,
                    &records,
                    crate::design::decode::meta::bulk_stream_types(types, &entry.name),
                )
            },
            sources: paste_metadata
                .and_then(|metadata| {
                    super::super::meta::scan_design_primary_frames(scan, &entry.name, metadata)
                        .and_then(|frames| {
                            crate::design::decode::presentation::browser_node_suffixes(
                                bytes, metadata, &frames,
                            )
                        })
                        .ok()
                })
                .unwrap_or_default(),
            copies: paste_metadata
                .and_then(|metadata| {
                    crate::design::decode::presentation::scan_presentation_scene_node_guids(
                        scan,
                        &entry.name,
                        bytes,
                        metadata,
                    )
                    .ok()
                })
                .unwrap_or_default(),
            groups: paste_metadata
                .and_then(|metadata| {
                    super::base_feature::paste_groups::group_sources(stream_view, metadata).ok()
                })
                .unwrap_or_default(),
            moves: paste_metadata
                .filter(|_| moves_bodies)
                .and_then(|metadata| {
                    super::base_feature::paste_groups::move_groups(stream_view, metadata).ok()
                })
                .unwrap_or_default(),
        };
        let mut direct_joint_origin_offsets = HashSet::new();
        let mut identity_joint_origins = HashMap::new();
        let mut mesh_scope_ranges = HashMap::new();
        if full_history_payloads
            && class_types.values().any(|info| {
                !info.entities.is_empty()
                    && cadmpeg_f3d_native::records::feature::mesh_face_groups::SCOPE_TYPES
                        .iter()
                        .any(|(guid, _, _)| info.is_type(guid))
            })
        {
            if let Some(meta) =
                crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
            {
                for frame in crate::metastream::primary_record_frames(&meta, bytes.len())? {
                    if cadmpeg_f3d_native::records::feature::mesh_face_groups::SCOPE_TYPES
                        .iter()
                        .any(|(guid, _, _)| stream_types.is(frame.entity_id, guid))
                        && frame.member_end < frame.end
                    {
                        mesh_scope_ranges.insert(frame.entity_id, (frame.start, frame.member_end));
                    }
                }
            }
        }
        let placement_owners = std::sync::OnceLock::new();
        let joint_claims = std::sync::OnceLock::new();
        let kept_copies = body_owners
            .values()
            .flatten()
            .filter_map(TimelineBodyOwner::kept_copy)
            .collect::<HashSet<_>>();
        let sketch_entities = sources
            .entities
            .iter()
            .filter(|entity| {
                native_stream(&entity.id) == Some(stream.as_str()) && entity.in_sketch_module()
            })
            .collect::<Vec<_>>();
        let stream_ctx = StreamScopeContext {
            scan,
            entry_name: &entry.name,
            stream_view,
            bytes,
            records: &records,
            stream_types: &stream_types,
            registrations: &registrations,
            class_types: &class_types,
            operation_base: super::position::operation_base_version(
                class_types.values().map(|row| &***row),
            ),
            axis_classes: &axis_classes,
            chamfer_versions: ChamferVersions::from_rows(&class_types),
            body_owners: &body_owners,
            kept_copies: &kept_copies,
            sketch_entities: &sketch_entities,
            split_face_frames: &split_face_frames,
            paste_nodes: &paste_nodes,
            mesh_scope_ranges: &mesh_scope_ranges,
            placement_owners: &placement_owners,
            joint_claims: &joint_claims,
            sources,
            mode,
            owner_targets: &owner_targets,
        };
        let headers = parameter_scope_candidate_headers(bytes, &records)?;
        let chunks = headers.chunks(32).collect::<Vec<_>>();
        let parts = ctx.try_map_ordered_with(
            Schedule::at_once(cadmpeg_core::parallelism()),
            &chunks,
            |ctx, chunk| decode_header_chunk(ctx, &stream_ctx, chunk),
        )?;
        for part in parts {
            given_up.extend(part.given_up);
            out.extend(part.scopes);
            losses.extend(part.losses);
            work_plane_inferred_axes.extend(part.work_plane_inferred_axes);
            direct_joint_origin_offsets.extend(part.direct_joint_origin_offsets);
            identity_joint_origins.extend(part.identity_joint_origins);
            open_paths.extend(part.open_paths);
        }
        super::edge_flange::bind(
            ctx,
            bytes,
            &records,
            &stream_types,
            &mut out[stream_scope_start..],
        )?;
        super::contour::bind(
            bytes,
            &records,
            &stream_types,
            sources,
            &mut out[stream_scope_start..],
        );
        super::convert::bind(
            bytes,
            &records,
            &stream_types,
            sources,
            &mut out[stream_scope_start..],
        );
        super::rip::bind(
            bytes,
            &records,
            &stream_types,
            &mut out[stream_scope_start..],
        );
        super::corner_closure::bind(
            bytes,
            &records,
            &stream_types,
            &mut out[stream_scope_start..],
        );
        super::fold::bind(
            ctx,
            bytes,
            &records,
            &stream_types,
            sources,
            &mut out[stream_scope_start..],
        )?;
        bind_joint_origin_frames_from_assemblies(
            bytes,
            &mut out[stream_scope_start..],
            &direct_joint_origin_offsets,
            &mut losses,
        );
        bind_axial_assembly_operand_targets(
            bytes,
            &records,
            &mut out[stream_scope_start..],
            &mut losses,
        );
        fill_identity_joint_origins(
            bytes,
            &mut out[stream_scope_start..],
            identity_joint_origins,
            &mut losses,
        );
        super::geometric_relationship::bind_numbered_paths(
            stream_view,
            &records,
            &stream_types,
            scan,
            &mut out[stream_scope_start..],
            &mut losses,
        )?;
        bind_reciprocal_hole_thread_suppression(
            bytes,
            &mut out[stream_scope_start..],
            &mut losses,
        )?;
        if mode == PrereqMode::FullDesign {
            let moves_to_components = body_owners.values().flatten().any(|owner| !owner.pastes());
            let removals = moves_to_components
                .then(|| {
                    crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)
                        .ok()
                        .flatten()
                })
                .flatten()
                .and_then(|metadata| removals_of_moved_bodies(stream_view, &metadata).ok())
                .unwrap_or_default();
            let unread = records_without_scope(
                bytes,
                &records,
                &stream_types,
                &out[stream_scope_start..],
                &removals,
            );
            losses.extend(
                unread.iter().filter_map(|(family, records)| {
                    unread_records_loss(family, records, &entry.name)
                }),
            );
        }
    }
    Ok(StreamScopes {
        decoded: DecodedParameterScopes {
            given_up,
            scopes: out,
            losses,
            work_plane_inferred_axes,
        },
        open_paths,
    })
}

fn join_position_paths(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
    entry: &cadmpeg_core::ContainerEntry,
    scopes: &mut [DesignParameterScope],
    mut open_paths: HashMap<String, super::position::OpenPaths>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if open_paths.is_empty() {
        return;
    }
    let Some(view) = scan.entry_view(&entry.name) else {
        return;
    };
    let bytes = view.window();
    let types = crate::design::decode::meta::stream_types_by_entity(sources.types, &entry.name);
    for scope in scopes {
        let Some(open) = open_paths.remove(&scope.id) else {
            continue;
        };
        let Some(mut positions) = scope.captured_positions.take() else {
            continue;
        };
        let set_aside =
            super::position::join_paths(ctx, bytes, scope, &types, &mut positions, open);
        losses.extend(super::position::assumptions(
            bytes, scope, &types, &positions, set_aside,
        ));
        scope.captured_positions = Some(positions);
    }
}

/// The records of each feature type that have no admitted scope. The type table
/// of the stream gives the type, because tables inside other records store
/// class tags in the form of a record header. A rigid-group frame that is kept
/// as undecoded is reported there. A paste object whose owned scope is read is
/// read with that scope. So is each scope of `removals`, which gives the
/// body-to-component object that names it.
fn records_without_scope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    scopes: &[DesignParameterScope],
    removals: &HashMap<u64, u64>,
) -> BTreeMap<String, BTreeSet<u32>> {
    let objects = scopes
        .iter()
        .filter_map(|scope| {
            scope
                .base_feature_construction()
                .and_then(DesignBaseFeatureConstruction::timeline_owner)
        })
        .collect::<HashSet<_>>();
    let is_read = |object: u64| u32::try_from(object).is_ok_and(|object| objects.contains(&object));
    let removed = removals
        .iter()
        .filter(|(_, object)| is_read(**object))
        .filter_map(|(removal, _)| u32::try_from(*removal).ok());
    let admitted = scopes
        .iter()
        .map(|scope| scope.record_index)
        .chain(objects.iter().copied())
        .chain(removed)
        .collect::<HashSet<_>>();
    let mut unread = BTreeMap::<_, BTreeSet<u32>>::new();
    for (entity, (guid, _)) in types {
        let Ok(record_index) = u32::try_from(entity) else {
            continue;
        };
        let family = match family::from_type_guid(guid) {
            Some(kind) => kind.to_string(),
            None if guid.eq_ignore_ascii_case(family::PASTE_TYPE) => "paste".to_owned(),
            None => continue,
        };
        let starts = records.offsets(record_index);
        if !starts.is_empty()
            && !admitted.contains(&record_index)
            && !starts.iter().any(|start| {
                unparsed_rigid_group_frame(bytes, records, record_index, u64_from_index(*start))
                    .is_some()
            })
        {
            unread.entry(family).or_default().insert(record_index);
        }
    }
    unread
}

/// The loss for the `records` of one feature type that have no admitted scope.
fn unread_records_loss(family: &str, records: &BTreeSet<u32>, stream: &str) -> Option<LossNote> {
    let mut named = NamedRecords::default();
    for record in records {
        named.push(&record.to_string());
    }
    let code = if family == "Position" {
        crate::loss::F3dLossCode::PositionEnvelopeUnparsed
    } else {
        crate::loss::F3dLossCode::FeatureScopeEnvelopeUnparsed
    };
    (!named.is_empty()).then(|| {
        code.note(format!(
            "{} {family} record(s) of {stream} have no admitted scope frame; their features are not read. Records: {named}.",
            named.count()
        ))
    })
}

fn decode_header_chunk(
    ctx: &DecodeContext<'_>,
    stream_ctx: &StreamScopeContext<'_>,
    headers: &[RecordFrame],
) -> Result<HeaderChunkOutput, CodecError> {
    use scope::DesignFeatureKind as Kind;
    let &ParameterScopeSources {
        parameters,
        parameter_owners,
        component_occurrences,
        recipes,
        ..
    } = stream_ctx.sources;
    let scan = stream_ctx.scan;
    let stream_view = stream_ctx.stream_view;
    let bytes = stream_ctx.bytes;
    let records = stream_ctx.records;
    let stream_types = stream_ctx.stream_types;
    let class_types = stream_ctx.class_types;
    let axis_classes = stream_ctx.axis_classes;
    let body_owners = stream_ctx.body_owners;
    let split_face_frames = stream_ctx.split_face_frames;
    let paste_nodes = stream_ctx.paste_nodes;
    let mesh_scope_ranges = stream_ctx.mesh_scope_ranges;
    let mode = stream_ctx.mode;
    let owner_targets = stream_ctx.owner_targets;
    let mut out = HeaderChunkOutput::default();
    let given_up = &mut out.given_up;
    let losses = &mut out.losses;
    let work_plane_inferred_axes = &mut out.work_plane_inferred_axes;
    let direct_joint_origin_offsets = &mut out.direct_joint_origin_offsets;
    let open_paths = &mut out.open_paths;
    for header in headers {
        let type_guid = header
            .class_tag
            .as_str()
            .parse::<u32>()
            .ok()
            .and_then(|tag| class_types.get(&tag))
            .map(|row| row.type_guid.as_str());
        if mode != PrereqMode::FullDesign {
            if let Some(known_kind) = type_guid.and_then(family::from_type_guid) {
                if !should_keep_scope(mode, &known_kind, header.record_index, owner_targets) {
                    continue;
                }
            }
        }
        let Some(ParsedScope {
            mut scope,
            extrude_loss,
        }) = parse_registered_parameter_scope(
            bytes,
            records,
            header.record_index,
            &header.class_tag,
            header.byte_offset,
            type_guid,
            stream_ctx.operation_base,
        )?
        else {
            if let Some((tail_length, end)) =
                unparsed_rigid_group_frame(bytes, records, header.record_index, header.byte_offset)
            {
                let start = usize::try_from(header.byte_offset)
                    .map_err(|_| CodecError::malformed("F3D rigid-group frame offset"))?;
                let mut frames = Vec::new();
                crate::design::decode::record::RecordFrame::new(stream_ctx.entry_name, start, end)
                    .give_up(
                        cadmpeg_ir::unknown::part::Cause::Undecoded,
                        format_args!("Design rigid-group frame {} in {} at {} has no admitted layout ({tail_length}-byte tail).", header.record_index, stream_ctx.entry_name, header.byte_offset),
                        &mut frames,
                    );
                given_up.extend(crate::design::decode::record::give_up_frames(
                    ctx, scan, frames,
                )?);
            }
            continue;
        };
        if !should_keep_scope(mode, &scope.kind(), header.record_index, owner_targets) {
            continue;
        }
        let extrude_version = class_types
            .get(&scope.class_tag.code())
            .filter(|row| row.is_type(EXTRUDE_TYPE_GUID))
            .map(|row| row.version);
        withhold_absent_walls(&mut scope, extrude_version);
        let assemble_grammar = super::assembly_v3::parse(bytes, &scope, stream_types);
        losses.extend(super::assembly_v3::unverified_slot_reference(
            &scope,
            type_guid,
            assemble_grammar.as_ref(),
        ));
        if let Some(grammar) = &assemble_grammar {
            losses.extend(super::assembly_v3::assumed_tail_state(
                &scope,
                stream_types,
                grammar,
            ));
        }
        let parameter_owners = if mode == PrereqMode::GeometryOnly
            && !component_occurrences.is_empty()
            && matches!(
                scope.kind(),
                Kind::Assemble | Kind::AsBuilt | Kind::RPattern | Kind::RectangularPattern
            ) {
            if let Some(owners) = stream_ctx.placement_owners.get() {
                owners.as_slice()
            } else {
                let decoded = crate::design::decode::parameters::placement_owners(scan)?;
                stream_ctx.placement_owners.set(decoded).ok();
                stream_ctx
                    .placement_owners
                    .get()
                    .map_or(parameter_owners, Vec::as_slice)
            }
        } else {
            parameter_owners
        };
        if mesh_scope_ranges
            .get(&u64::from(scope.record_index))
            .is_some_and(|(start, _)| u64::try_from(*start).ok() != Some(scope.byte_offset()))
        {
            continue;
        }
        scope.id = design_record_id(
            stream_ctx.entry_name,
            ":design-parameter-scope#",
            scope.byte_offset(),
        );
        if scope.kind() == scope::DesignFeatureKind::Extrude {
            let start = usize::try_from(scope.byte_offset())
                .map_err(|_| CodecError::malformed("F3D Extrude scope offset"))?;
            if let Some(prologue) = scope.extrude_prologue() {
                losses.extend(super::extrude::decoded_prologue_losses(
                    bytes, start, &scope.id, prologue,
                ));
                losses.extend(flagged_wall_block_loss(bytes, &scope));
            }
            losses.extend(extrude_loss);
        }
        if scope.companion_suppressed.is_some() {
            losses.extend(reciprocal_hole_suppression_loss(bytes, &scope));
        }
        let type_info = stream_types.get(u64::from(scope.record_index));
        if scope.kind() == scope::DesignFeatureKind::BoundaryFill {
            let construction =
                super::boundary_fill::decode(ctx, stream_view, &scope, stream_types)?;
            if let scope::DesignScopePayloadMut::BoundaryFill(slot) = scope.payload_mut() {
                slot.prefix = construction;
            }
        }
        if let scope::DesignScopePayload::SilhouetteSplit(_) = scope.payload() {
            let operation =
                super::silhouette_split::decode(ctx, bytes, records, &scope, stream_types, losses)?;
            if let scope::DesignScopePayloadMut::SilhouetteSplit(slot) = scope.payload_mut() {
                *slot = operation;
            }
        }
        if let Some(operation) = scope.ruled_surface_operation() {
            let direction = super::surface_ruled::direction(
                ctx,
                bytes,
                records,
                &scope,
                operation,
                stream_types,
            )?;
            if let Some(operation) = scope.ruled_surface_operation_mut() {
                operation.direction = direction;
            }
        }
        if matches!(
            scope.kind(),
            scope::DesignFeatureKind::Rib | scope::DesignFeatureKind::Web
        ) {
            let operation = super::rib::decode(bytes, &scope, stream_types);
            if let scope::DesignScopePayloadMut::Rib(slot)
            | scope::DesignScopePayloadMut::Web(slot) = scope.payload_mut()
            {
                *slot = operation;
            }
        }
        if scope.kind() == scope::DesignFeatureKind::UnStitch {
            let operation = super::unstitch::decode(bytes, &scope);
            if let scope::DesignScopePayloadMut::UnStitch(slot) = scope.payload_mut() {
                *slot = operation;
            }
        }
        let face_groups = super::mesh_face_groups::decode_prefix(
            ctx,
            bytes,
            &scope,
            class_types.get(&scope.class_tag.code()).copied(),
            mesh_scope_ranges
                .get(&u64::from(scope.record_index))
                .copied(),
        )?;
        match scope.payload_mut() {
            scope::DesignScopePayloadMut::GenerateFaceGroups(slot)
            | scope::DesignScopePayloadMut::CombineFaceGroups(slot) => *slot = face_groups,
            _ => {}
        }
        if stream_types.is(scope.record_index, super::position::TYPE_GUID) {
            let captured = super::position::decode(
                ctx,
                bytes,
                records,
                &scope,
                stream_types,
                stream_ctx.operation_base,
            )?;
            losses.extend(match &captured {
                Some((_, open)) if !open.is_empty() => None,
                Some((positions, _)) => {
                    super::position::assumptions(bytes, &scope, stream_types, positions, false)
                },
                None => Some(crate::loss::F3dLossCode::PositionEnvelopeUnparsed.note(format!(
                    "Position scope {} has no admitted captured-position envelope, or its rows, joints and paths exceed the retained budget; the decoder retains its native scope.", scope.id
                ))),
            });
            scope.captured_positions = captured.map(|(positions, open)| {
                if !open.is_empty() {
                    open_paths.insert(scope.id.clone(), open);
                }
                Box::new(positions)
            });
        }
        let normal = super::super::patch::surface_patch_normal(bytes, &scope, type_info);
        let selection =
            super::super::patch::surface_patch_selection(ctx, bytes, &scope, type_info)?;
        if let scope::DesignScopePayloadMut::SurfacePatch(patch) = scope.payload_mut() {
            patch.normal = normal;
            patch.selection = selection;
        }
        let emboss = exact_emboss_construction(ctx, bytes, &scope)?;
        if let scope::DesignScopePayloadMut::Emboss(slot) = scope.payload_mut() {
            *slot = emboss;
        }
        let path_pattern =
            super::path_pattern::exact_path_pattern_settings(bytes, records, &scope, class_types);
        if let scope::DesignScopePayloadMut::PathPattern(slot) = scope.payload_mut() {
            *slot = path_pattern;
        }
        if let Some(loss) = extrude_extent_native_loss(&scope) {
            losses.push(loss);
        }
        super::split::decode_split_tool_extension(bytes, stream_types, &mut scope, losses);
        bind_coil_extent_from_parameters(&mut scope, parameters, parameter_owners);
        let version = class_types
            .get(&scope.class_tag.code())
            .filter(|row| row.is_type(HEM_GUID))
            .map(|row| row.version);
        bind_hem_operation_from_parameters(
            bytes,
            &mut scope,
            version,
            parameters,
            parameter_owners,
        );
        if design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Sketch) {
            let start = usize::try_from(scope.byte_offset()).ok();
            let end = usize::try_from(scope.paired_byte_offset()).ok();
            let frame = start
                .zip(end)
                .and_then(|(start, end)| bytes.get(start..end));
            if let Some((entity, relative_offset)) = frame.and_then(|frame| {
                sketch_scope_entity(
                    bytes,
                    frame,
                    scope.record_index,
                    stream_ctx.sketch_entities,
                    records,
                )
            }) {
                let Some(entity_reference_offset) = scope
                    .byte_offset()
                    .checked_add(u64_from_index(relative_offset))
                else {
                    continue;
                };
                if let scope::DesignScopePayloadMut::Sketch(slot) = scope.payload_mut() {
                    let entity_id = entity.entity_id.clone();
                    *slot = Some(scope::DesignSketchEntityBinding {
                        entity_id,
                        entity_reference_offset,
                    });
                }
            }
        }
        if scope.kind() == scope::DesignFeatureKind::WorkPlane {
            if let Some((frame, inferred_axes)) = exact_work_plane_frame(bytes, records, &scope) {
                if inferred_axes != [0, 0] {
                    work_plane_inferred_axes
                        .insert(scope.id.clone(), (frame.transform_offset, inferred_axes));
                }
                if let scope::DesignScopePayloadMut::WorkPlane(slot) = scope.payload_mut() {
                    *slot = Some(scope::DesignWorkPlaneTransform {
                        work_plane_transform: frame.transform,
                        work_plane_transform_offset: frame.transform_offset,
                        reference: frame.reference.map(|(record_index, offset)| {
                            scope::DesignWorkPlaneReference {
                                work_plane_reference: record_index,
                                work_plane_reference_offset: offset,
                            }
                        }),
                        work_plane_construction: None,
                        input_selections: None,
                        work_plane_entity: None,
                        work_plane_component_transform: None,
                    });
                }
            }
        }
        if scope.kind() == scope::DesignFeatureKind::WorkAxis {
            let evidence = super::work_axes::decode_work_axis(
                ctx,
                stream_view,
                records,
                &scope,
                stream_ctx.entry_name,
                super::work_axes::WorkAxisRegistrations {
                    entities: stream_types,
                    classes: axis_classes,
                },
                given_up,
            )?;
            if let scope::DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() {
                *slot = Some(evidence);
            }
        }
        if matches!(
            scope.kind(),
            scope::DesignFeatureKind::JointOrigin | scope::DesignFeatureKind::CoordinateSystem
        ) {
            let transform =
                |frame: ScopePlacementFrame, carrier| scope::DesignJointOriginTransform {
                    joint_origin_transform: frame.transform,
                    joint_origin_transform_offset: frame.transform_offset,
                    carrier,
                    reference: frame.reference.map(|(record_index, offset)| {
                        scope::DesignJointOriginReference {
                            joint_origin_reference: record_index,
                            joint_origin_reference_offset: offset,
                        }
                    }),
                };
            let framed = match direct_joint_origin_frame(bytes, records, &scope, stream_types) {
                Some((frame, carrier))
                    if scope.kind() == scope::DesignFeatureKind::JointOrigin
                        && carrier.stores_identity_marker() =>
                {
                    out.identity_joint_origins
                        .insert(scope.byte_offset(), transform(frame, Some(carrier)));
                    exact_joint_origin_frame(bytes, records, &scope).map(|frame| (frame, None))
                }
                Some((frame, carrier)) => {
                    direct_joint_origin_offsets.insert(scope.byte_offset());
                    Some((frame, Some(carrier)))
                }
                None => exact_joint_origin_frame(bytes, records, &scope).map(|frame| (frame, None)),
            };
            if let Some((frame, carrier)) = framed {
                if let scope::DesignScopePayloadMut::JointOrigin(slot)
                | scope::DesignScopePayloadMut::CoordinateSystem(slot) = scope.payload_mut()
                {
                    *slot = Some(transform(frame, carrier));
                }
            }
        }
        {
            let construction = exact_work_point_construction(bytes, records, &scope, stream_types);
            if let scope::DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_hole_construction(
                ctx,
                bytes,
                records,
                &scope,
                stream_types,
                &scope::DesignFeatureKind::Hole,
            )?;
            let extent = super::hole::hole_extent(
                bytes,
                &scope,
                scope
                    .class_tag
                    .as_str()
                    .parse::<u32>()
                    .ok()
                    .and_then(|tag| class_types.get(&tag))
                    .map(|row| row.version),
            );
            if let scope::DesignScopePayloadMut::Hole(slot) = scope.payload_mut() {
                slot.point = construction.map(|hole| {
                    losses.extend(hole.input_loss);
                    losses.extend(hole.location_loss);
                    hole.construction
                });
                slot.extent = extent;
            }
        }
        if let Some(placement) = exact_coil_placement(
            ctx,
            bytes,
            records,
            &scope,
            (recipes, stream_ctx.entry_name, losses),
        )? {
            if let scope::DesignScopePayloadMut::SpirePrimitive(slot)
            | scope::DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut()
            {
                slot.get_or_insert_with(Default::default).placement = Some(placement);
            }
        }
        if let Some(construction) =
            super::sphere::decode(bytes, records, &scope, parameter_owners, parameters)
                .map(cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Sphere)
                .or_else(|| {
                    exact_solid_primitive(bytes, records, &scope, parameter_owners, parameters)
                })
        {
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::SpherePrimitive(slot),
                    cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Sphere(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::TorusPrimitive(slot),
                    cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Torus(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::BoxPrimitive(slot),
                    cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Box(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::CylinderPrimitive(slot),
                    cadmpeg_f3d_native::records::feature::primitives::DesignSolidPrimitive::Cylinder(value),
                ) => *slot = Some(value),
                _ => {
                    return Err(CodecError::NotImplemented(
                        "F3D solid primitive payload kind mismatch".into(),
                    ));
                }
            }
        }
        {
            let construction = exact_direct_face_operation(bytes, records, &scope);
            let shell_losses = match &construction {
                Some(direct_face::DesignDirectFaceOperation::Shell(value)) => {
                    super::direct_face::shell_auxiliary_references_loss(&scope, value)
                        .into_iter()
                        .chain(super::direct_face::shell_thickness_losses(&scope, value))
                        .collect()
                }
                _ => Vec::new(),
            };
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::OffsetFaces(slot),
                    Some(direct_face::DesignDirectFaceOperation::OffsetFaces(value)),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::Shell(slot),
                    Some(direct_face::DesignDirectFaceOperation::Shell(value)),
                ) => {
                    losses.extend(shell_losses);
                    *slot = Some(value);
                }
                _ => {}
            }
        }
        {
            let construction = exact_thicken_operation(ctx, bytes, records, &scope, losses)?;
            if let scope::DesignScopePayloadMut::Thicken(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        if scope.kind() == scope::DesignFeatureKind::Align {
            let mut envelope = super::align::decode_align_envelope(bytes, &scope);
            if let Some(envelope) = envelope.as_mut() {
                envelope.construction = super::align::construction::decode_align_construction(
                    bytes, records, &scope, envelope,
                );
                envelope.motion = super::direct_face::exact_align_operation(
                    bytes,
                    records,
                    envelope,
                    class_types,
                );
                if let Some(operation) = &envelope.motion {
                    losses.extend(marked_move_transform_loss(
                        bytes,
                        records,
                        &scope,
                        operation,
                        class_types,
                    ));
                }
            }
            if let scope::DesignScopePayloadMut::Align(slot) = scope.payload_mut() {
                *slot = envelope;
            }
        }
        {
            let construction = exact_move_operation(bytes, records, &scope, class_types);
            if let Some(operation) = &construction {
                losses.extend(marked_move_transform_loss(
                    bytes,
                    records,
                    &scope,
                    operation,
                    class_types,
                ));
                losses.extend(move_transform_references_loss(&scope, operation));
                losses.extend(move_transform_prefix_losses(&scope, operation));
            }
            if let scope::DesignScopePayloadMut::Move(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        if let Some(operation) = exact_modify_operation(bytes, records, &scope, class_types) {
            losses.extend(marked_move_transform_loss(
                bytes,
                records,
                &scope,
                &operation.motion,
                class_types,
            ));
            losses.extend(move_transform_references_loss(&scope, &operation.motion));
            losses.extend(move_transform_prefix_losses(&scope, &operation.motion));
            if let scope::DesignScopePayloadMut::Modify(slot) = scope.payload_mut() {
                *slot = Some(operation);
            }
        }
        {
            let construction =
                exact_move_face_operation(bytes, records, &scope, class_types, losses);
            if let Some(operation) = &construction {
                losses.extend(move_transform_references_loss(&scope, operation));
                losses.extend(move_transform_prefix_losses(&scope, operation));
            }
            if let scope::DesignScopePayloadMut::MoveFace(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_scale_operation(
                bytes,
                records,
                &scope,
                stream_types,
                parameters,
                parameter_owners,
                losses,
            );
            if let scope::DesignScopePayloadMut::Scale(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_surface_extend_operation(bytes, records, &scope, losses);
            if let Some(operation) = &construction {
                losses.extend(surface_extend_loss(&scope.id, operation));
            }
            if let scope::DesignScopePayloadMut::SurfaceExtend(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_replace_face_operation(ctx, bytes, &scope)?;
            if let scope::DesignScopePayloadMut::ReplaceFace(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_surface_untrim_operation(ctx, bytes, records, &scope, losses)?;
            if let scope::DesignScopePayloadMut::SurfaceUntrim(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction =
                exact_surface_offset_operation(bytes, records, &scope, recipes, losses)?;
            if let scope::DesignScopePayloadMut::SurfaceOffset(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        if let Some(parameters) =
            exact_fixed_extrude_parameters(bytes, records, &scope, parameters, parameter_owners)
        {
            {
                let value = Some(parameters);
                if let scope::DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() {
                    slot.get_or_insert_with(Default::default)
                        .fixed_extrude_parameters = value;
                }
            }
        }
        {
            let construction =
                exact_fixed_fillet_parameters(bytes, records, &scope, parameters, parameter_owners);
            let sets = fillet_set_list(
                bytes,
                records,
                &scope,
                parameters,
                parameter_owners,
                stream_types,
            )
                .map(|(sets, notes)| {
                    if notes.run_flag_clear {
                        losses.push(crate::loss::F3dLossCode::FeatureFilletRunFlagUnread.note(format!(
                            "Fillet {} stores zero in the flag of its flag run; the meaning of the flag is open (DR-390).",
                            scope.id
                        )));
                    }
                    if notes.earlier_form_assumed {
                        losses.push(crate::loss::F3dLossCode::FeatureFilletSetVersionAssumed.note(format!(
                            "Fillet {} stores a set or a flag run whose reading is assumed: a set in another form than the current one or of another type or type version than 10, a compact flag run, the current flag run in a scope of another type or type version than 3, a reference with an inline type, sets that state no order, or a set that names no tangency weight. In a list with a constant set, other than a short one, that names no tangency weight, the sizes and weights are read as without a set list, and no tangent chain or curvature continuity is stated (DR-390).",
                            scope.id
                        )));
                    }
                    if notes.padding_assumed {
                        losses.push(crate::loss::F3dLossCode::FeatureFilletPaddingAssumed.note(format!(
                            "Fillet {} stores a nonzero value in the reserved byte of its flag run (DR-390); the byte is not read.",
                            scope.id
                        )));
                    }
                    sets
                });
            let full_rounds = full_round_list(bytes, records, &scope, stream_types);
            if full_rounds.is_some() {
                losses.push(crate::loss::F3dLossCode::FeatureFilletFullRoundFieldsOpen.note(format!(
                    "Fillet {} is a full round; the native record keeps the identity references, the tail reference, the word, and the scalar of its selections, and its stored side faces are read as the automatic sides (DR-4212).",
                    scope.id
                )));
            }
            if let scope::DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() {
                *slot = match full_rounds {
                    Some(list) => {
                        cadmpeg_f3d_native::records::feature::fillet_set::DesignFilletScope::full_rounds(list)
                    }
                    None => cadmpeg_f3d_native::records::feature::fillet_set::DesignFilletScope::admit(
                        construction,
                        sets,
                    ),
                };
            }
        }
        {
            let versions = stream_ctx.chamfer_versions.of_scope(&scope, class_types);
            let statement =
                chamfer_statement(bytes, records, &scope, versions, parameter_owners, losses);
            if let scope::DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() {
                *slot = statement;
            }
        }
        if let Some(construction) =
            exact_path_feature_construction(bytes, records, &scope, parameter_owners)
        {
            if let cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction::Loft(
                value,
            ) = &construction
            {
                losses.extend(loft_settings_loss(bytes, &scope, value));
                losses.extend(loft_lists_loss(&scope, value));
                let type_version = class_types
                    .get(&scope.class_tag.code())
                    .map(|row| row.version);
                losses.extend(loft_version_losses(&scope, value, type_version));
            }
            if let cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction::Revolve(
                value,
            ) = &construction
            {
                losses.extend(referenced_revolve_reference_loss(bytes, &scope, value));
            }
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::Revolve(slot),
                    cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction::Revolve(
                        value,
                    ),
                ) => {
                    *slot = Some(value);
                    if let Some(length) = marker_one_revolve_assumed_length(bytes, &scope) {
                        losses.push(crate::loss::F3dLossCode::FeatureRevolveLayoutAssumed.note(
                                format!("Revolve scope {} reads its {length}-byte token-independent frame with the marker-one field offsets (DR-269).", scope.id),
                            ));
                    }
                }
                (
                    scope::DesignScopePayloadMut::Loft(slot),
                    cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction::Loft(
                        value,
                    ),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::Sweep(slot),
                    cadmpeg_f3d_native::records::feature::path_features::DesignPathFeatureConstruction::Sweep(
                        value,
                    ),
                ) => {
                    *slot = Some(scope::DesignSweepScope {
                        construction: Some(value),
                        sweep_profile: None,
                    });
                }
                _ => {
                    return Err(CodecError::NotImplemented(
                        "F3D path feature payload kind mismatch".into(),
                    ))
                }
            }
        } else if crate::design::design_feature_family(&scope.kind())
            == Some(crate::design::DesignFeatureFamily::Revolve)
        {
            losses.push(crate::loss::F3dLossCode::FeatureRevolveFrameUnmatched.note(format!(
                    "Revolve scope {} has a {}-byte token-independent frame with {} ordered references that matches no Revolve form; its construction stays undecoded.",
                    scope.id,
                    parameter_scope_payload_length(&scope).map_or_else(|| "unmeasured".to_owned(), |length| length.to_string()),
                    scope.reference_members().len()
                )));
        }
        {
            let construction = exact_combine_operation(
                bytes,
                records,
                &scope,
                (stream_types, ListForm::of(&scope, class_types)),
                losses,
            );
            if let scope::DesignScopePayloadMut::Combine(slot) = scope.payload_mut() {
                slot.operation = construction;
            }
        }
        {
            let construction =
                super::split_face::split_face_operation(ctx, bytes, &scope, split_face_frames)?;
            if let scope::DesignScopePayloadMut::SplitFace(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_thread_construction(bytes, &scope, parameter_owners)
                .map_err(|refusal| {
                    losses.extend(thread_construction_loss(bytes, &scope, refusal));
                })
                .ok();
            losses.extend(
                construction
                    .as_ref()
                    .and_then(|construction| thread_modeled_flag_loss(&scope, construction)),
            );
            losses.extend(
                construction
                    .as_ref()
                    .and_then(|construction| thread_full_length_loss(&scope, construction)),
            );
            losses.extend(
                construction.as_ref().and_then(|construction| {
                    thread_modeled_entries_loss(bytes, &scope, construction)
                }),
            );
            if let scope::DesignScopePayloadMut::Thread(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let type_version = class_types
                .get(&scope.class_tag.code())
                .map(|row| row.version);
            let construction = exact_draft_operation_with_owners(
                bytes,
                records,
                &scope,
                type_version,
                parameter_owners,
            );
            if let scope::DesignScopePayloadMut::Draft(slot) = scope.payload_mut() {
                *slot = construction;
            }
            losses.extend(earlier_draft_control_loss(&scope, type_version));
        }
        {
            let construction = exact_circular_pattern_construction_with_owners(
                bytes,
                records,
                &scope,
                parameter_owners,
            )?;
            losses.extend(construction.as_ref().and_then(|stored| {
                super::pattern::linked_axis_loss(bytes, records, &scope.id, stored)
            }));
            if let scope::DesignScopePayloadMut::CPattern(slot)
            | scope::DesignScopePayloadMut::CircularPattern(slot) = scope.payload_mut()
            {
                *slot = construction;
            }
        }
        {
            let construction = rectangular_construction_or_native(
                exact_rectangular_pattern_construction(
                    bytes,
                    records,
                    &scope,
                    parameter_owners,
                    (stream_types, stream_ctx.registrations),
                ),
                &scope.id,
                losses,
            )?;
            if let Some(construction) = &construction {
                losses.extend(super::pattern::linked_direction_losses(
                    bytes,
                    records,
                    &scope.id,
                    construction.directions(),
                ));
                losses.extend(super::pattern::lone_direction_two_record_loss(
                    bytes,
                    records,
                    &scope,
                    construction,
                    stream_ctx.registrations,
                ));
            }
            if let scope::DesignScopePayloadMut::RPattern(slot)
            | scope::DesignScopePayloadMut::RectangularPattern(slot) = scope.payload_mut()
            {
                *slot = construction;
            }
        }
        {
            let mut construction = exact_assembly_alignment_with_types(
                bytes,
                records,
                &scope,
                parameter_owners,
                stream_types,
                assemble_grammar.as_ref(),
            );
            if let Some(alignment) = &mut construction {
                losses.extend(super::assembly_v3::separate_joint::bind(
                    &super::assembly_v3::separate_joint::Sources {
                        bytes,
                        records,
                        types: stream_types,
                        owners: parameter_owners,
                        occurrences: component_occurrences,
                    },
                    &scope,
                    alignment,
                    assemble_grammar.as_ref(),
                    || {
                        stream_ctx.joint_claims.get_or_init(|| {
                            super::assembly_v3::separate_joint::joint_claims(
                                bytes,
                                records,
                                stream_types,
                                |record, at| stated_joint(bytes, records, stream_types, record, at),
                            )
                        })
                    },
                ));
                losses.extend(super::assembly_v3::fixed_layout_losses(
                    &scope,
                    alignment,
                    stream_types,
                    assemble_grammar.as_ref(),
                ));
            }
            if let Some(alignment) = construction
                .as_mut()
                .filter(|_| crate::design::assembly::rigid_as_built_scope(&scope))
            {
                alignment.joint_code = super::as_built_joint_code::read(
                    bytes,
                    records,
                    scope.record_index,
                    stream_types,
                );
            }
            if let Some(paths) = construction
                .as_ref()
                .and_then(|alignment| alignment.operand_path_refs())
            {
                for path in paths {
                    losses.extend(
                        super::assembly_operand_paths::version_four_wide_prefix_loss(
                            bytes,
                            path,
                            stream_types,
                        ),
                    );
                }
            }
            if let scope::DesignScopePayloadMut::Assemble(slot)
            | scope::DesignScopePayloadMut::AsBuilt(slot) = scope.payload_mut()
            {
                *slot = construction;
            }
        }
        let legacy_carriers = scope
            .assembly_alignment()
            .and_then(|alignment| {
                let assembly::DesignAssemblyAlignmentForm::Solved {
                    solved_frame,
                    carriers: None,
                    ..
                } = alignment.form.as_ref()?
                else {
                    return None;
                };
                let operands = match exact_legacy_as_built_421_operands(
                    ctx,
                    bytes,
                    records,
                    &scope,
                    stream_types,
                    (recipes, solved_frame),
                    (stream_ctx.entry_name, losses),
                ) {
                    Ok((operands, input_loss)) => {
                        losses.extend(input_loss);
                        operands?
                    }
                    Err(error) => return Some(Err(error)),
                };
                Some(Ok(assembly::DesignAssemblyLegacyCarriers {
                    operands,
                    frames_field_present: true,
                }))
            })
            .transpose()?;
        if let (
            Some(assembly::DesignAssemblyAlignment {
                form: Some(assembly::DesignAssemblyAlignmentForm::Solved { carriers, .. }),
                ..
            }),
            Some(legacy),
        ) = (scope.assembly_alignment_mut(), legacy_carriers)
        {
            *carriers = Some(legacy);
        }
        {
            let construction = component_insert_construction(bytes, records, &scope, losses)?;
            let mut unresolved_placement = construction
                .is_none()
                .then(|| {
                    super::component_constructions::unresolved_component_insert_placement(
                        bytes, &scope,
                    )
                })
                .flatten();
            if let Some(placement) = &mut unresolved_placement {
                if let Some((carrier, key)) =
                    super::component_constructions::unresolved_component_insert_carrier(
                        bytes, records, &scope,
                    )?
                {
                    placement.carrier_record_index = Some(carrier);
                    placement.occurrence_key = key;
                }
            }
            if let scope::DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
                slot.construction = construction;
                slot.unresolved_placement = unresolved_placement;
            }
            losses.extend(super::component_constructions::assumed_occurrence_key(
                bytes, records, &scope,
            )?);
        }
        {
            let mut construction =
                derived_instance::construction(ctx, bytes, records, &scope, component_occurrences)?;
            if let Some(construction) = &mut construction {
                construction.component_mirror = super::component_mirror::step(
                    ctx,
                    bytes,
                    records,
                    &scope,
                    stream_types,
                    construction,
                    losses,
                )?;
            }
            if let scope::DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_copy_paste_component_operation(
                bytes,
                records,
                &scope,
                component_occurrences,
            )?;
            if let scope::DesignScopePayloadMut::CopyPaste(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        scope.occurrence_transfer = super::occurrence_transfer::exact_occurrence_transfer(
            bytes,
            records,
            &scope,
            stream_types,
        );
        scope.occurrence_transfer_intent = super::occurrence_transfer::occurrence_transfer_intent(
            bytes,
            records,
            &scope,
            stream_types,
        );
        bind_component_pattern_occurrences(&mut scope, component_occurrences)?;
        scope.component_pattern = super::component_pattern::run(
            ctx,
            bytes,
            records,
            &scope,
            stream_types,
            component_occurrences,
        )?;
        {
            let construction = if stream_ctx.kept_copies.contains(&scope.record_index) {
                None
            } else {
                exact_copy_paste_bodies_operation(bytes, records, &scope)
            };
            if let scope::DesignScopePayloadMut::CopyPasteBodies(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let owned = match body_owners.get(&scope.record_index) {
                Some(owners) => timeline_owned_base_feature(
                    ctx,
                    stream_view,
                    &scope,
                    owners,
                    paste_nodes,
                    losses,
                )?,
                None => None,
            };
            let construction = match owned {
                Some(owned) => Some(owned),
                None => exact_base_feature_construction(bytes, &scope),
            };
            if let scope::DesignScopePayloadMut::BaseFeature(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }

        if scope.kind() == scope::DesignFeatureKind::GeometricRelationship {
            let relationship =
                super::geometric_relationship::read(stream_view, records, &scope, stream_types);
            if let Some(relationship) = &relationship {
                losses.extend(super::geometric_relationship::assumption_losses(
                    relationship,
                ));
                losses.extend(super::geometric_relationship::pose_losses(
                    stream_view,
                    records,
                    &scope,
                    stream_types,
                    relationship,
                ));
            }
            if let scope::DesignScopePayloadMut::GeometricRelationship(slot) = scope.payload_mut() {
                *slot = relationship;
            }
        }

        if scope.kind() == scope::DesignFeatureKind::MotionLink {
            let link = super::motion_link::read(stream_view, records, &scope, stream_types);
            if let scope::DesignScopePayloadMut::MotionLink(slot) = scope.payload_mut() {
                *slot = link;
            }
        }
        scope.item_name = super::item_name::read(bytes, records, &scope, stream_types);
        out.scopes.push(scope);
    }
    Ok(out)
}

fn sketch_scope_entity<'a>(
    bytes: &[u8],
    frame: &[u8],
    scope_record_index: u32,
    sketch_entities: &[&'a cadmpeg_f3d_native::records::entity_header::DesignEntityHeader],
    records: &IndexedRecordOffsets,
) -> Option<(
    &'a cadmpeg_f3d_native::records::entity_header::DesignEntityHeader,
    usize,
)> {
    let first_at = first_marked_reference_offsets(frame);
    let candidates = sketch_entities
        .iter()
        .copied()
        .filter_map(|entity| {
            let suffix = u32::try_from(entity.entity_id.suffix()).ok()?;
            Some((entity, *first_at.get(&suffix)?))
        })
        .collect::<Vec<_>>();
    if let [(entity, at)] = candidates.as_slice() {
        return Some((entity, at.checked_add(1)?));
    }
    let (entity, _) = candidates.first()?;
    if let Some(placement) = crate::design::decode::sketch::parse_scope_sketch_placement(
        bytes,
        frame,
        scope_record_index,
        &entity.entity_id,
        records,
    ) {
        let start = usize::try_from(placement.byte_offset()).ok()?;
        let end = usize::try_from(placement.paired_byte_offset()).ok()?;
        let placement_references = first_marked_reference_offsets(bytes.get(start..end)?);
        let mut shared = candidates.iter().copied().filter(|(entity, _)| {
            u32::try_from(entity.entity_id.suffix())
                .ok()
                .is_some_and(|suffix| placement_references.contains_key(&suffix))
        });
        if let (Some((entity, at)), None) = (shared.next(), shared.next()) {
            return Some((entity, at.checked_add(1)?));
        }
    }
    let mut plain = candidates.into_iter().filter_map(|(entity, _)| {
        let at = memchr::memchr_iter(1, frame).find(|at| {
            cadmpeg_f3d_native::bytes::local_reference_target(frame, *at, false).map(u64::from)
                == Some(entity.entity_id.suffix())
        })?;
        Some((entity, at))
    });
    match (plain.next(), plain.next()) {
        (Some((entity, at)), None) => Some((entity, at.checked_add(1)?)),
        _ => None,
    }
}

fn first_marked_reference_offsets(frame: &[u8]) -> HashMap<u32, usize> {
    let mut first_at = HashMap::new();
    for at in memchr::memchr_iter(1, frame) {
        if let Some(suffix) = cadmpeg_f3d_native::bytes::local_reference_target(frame, at, false)
            .or_else(|| cadmpeg_f3d_native::bytes::typed_local_reference_target(frame, at))
        {
            first_at.entry(suffix).or_insert(at);
        }
    }
    first_at
}

pub(crate) fn design_primary_frame_offsets(
    scan: &crate::container::ContainerScan,
) -> Result<std::collections::HashSet<(String, u64)>, CodecError> {
    let mut out = std::collections::HashSet::new();
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(meta) = crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
        else {
            continue;
        };
        let scope = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        for frame in crate::metastream::primary_record_frames(&meta, bytes.len())? {
            out.insert((scope.clone(), u64_from_index(frame.start)));
        }
    }
    Ok(out)
}

pub(crate) fn has_duplicate_scope_keys(scopes: &[DesignParameterScope]) -> bool {
    let mut seen = HashSet::with_capacity(scopes.len());
    scopes.iter().any(|scope| {
        let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
        !seen.insert((stream, scope.record_index))
    })
}

pub(crate) fn admit_history_bound_scope_variants(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scopes: &mut Vec<DesignParameterScope>,
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    primary_frames: &std::collections::HashSet<(String, u64)>,
) -> Result<SupersededScopeEnvelopes, CodecError> {
    let mut admitted = vec![true; scopes.len()];
    let mut superseded = SupersededScopeEnvelopes::default();
    let mut carried_flags = Vec::new();
    let mut groups = std::collections::BTreeMap::<(&str, u32), Vec<usize>>::new();
    for (index, scope) in scopes.iter().enumerate() {
        let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
        let key = (stream, scope.record_index);
        groups.entry(key).or_default().push(index);
    }

    for indices in groups.values() {
        let without_references = indices
            .iter()
            .copied()
            .filter(|index| super::position::has_no_references(&scopes[*index]))
            .collect::<Vec<_>>();
        let left_out = |count: usize| {
            format!(
                "{count} duplicate envelope(s) of Position record {} without ordered references were not decoded.",
                scopes[indices[0]].record_index
            )
        };
        let all_without_references = without_references.len() == indices.len();
        let referenced;
        let indices = if without_references.is_empty() || all_without_references {
            indices
        } else {
            superseded
                .tail_flags
                .push(left_out(without_references.len()));
            for index in &without_references {
                admitted[*index] = false;
            }
            referenced = indices
                .iter()
                .copied()
                .filter(|index| admitted[*index])
                .collect::<Vec<_>>();
            &referenced
        };
        let [first, following @ ..] = indices.as_slice() else {
            continue;
        };
        if following.is_empty() {
            continue;
        }
        let mut bound = Vec::new();
        for index in indices {
            let scope = &scopes[*index];
            let Some(state_id) = scope.history_state_id() else {
                continue;
            };
            let Some(previous_state_id) =
                cadmpeg_f3d_native::history_records::states::header_scope_previous_history_state_id(
                    scope, histories,
                )
            else {
                continue;
            };
            if cadmpeg_f3d_native::history_records::states::unique_header_history_state_pair(
                histories,
                state_id,
                previous_state_id,
            )
            .is_some()
            {
                bound.push((*index, (state_id, previous_state_id)));
            }
        }
        let mut primary = indices.iter().copied().filter(|index| {
            let scope = &scopes[*index];
            native_stream(&scope.id).is_some_and(|stream| {
                primary_frames.contains(&(stream.to_owned(), scope.byte_offset()))
            })
        });
        let primary_indexed = match (primary.next(), primary.next()) {
            (Some(index), None) => Some(index),
            _ => None,
        };
        let one_transition = bound.windows(2).all(|pair| pair[0].1 == pair[1].1);
        let (history_bound, multiple_history_bounds) = match bound.as_slice() {
            [] => (None, false),
            [(index, _)] => (Some(*index), false),
            _ if one_transition && primary_indexed.is_none() => (None, false),
            [(index, _), ..] => (Some(*index), true),
        };
        let mut comparison = EnvelopeComparison::Different;
        if history_bound.is_none() && !multiple_history_bounds {
            comparison = EnvelopeComparison::Equivalent;
            for index in following {
                comparison = comparison.max(compare_scope_variant_payloads(
                    ctx,
                    &scopes[*first],
                    &scopes[*index],
                )?);
                if comparison == EnvelopeComparison::Different {
                    break;
                }
            }
        }
        let later = following.iter().copied().fold(*first, |keep, index| {
            if scopes[index].byte_offset() >= scopes[keep].byte_offset() {
                index
            } else {
                keep
            }
        });
        let count_overflow =
            || CodecError::Malformed("Design scope envelope count overflows".into());
        let keep = match (
            history_bound,
            multiple_history_bounds,
            primary_indexed,
            comparison,
        ) {
            (Some(keep), false, _, _) => keep,
            (None, false, _, EnvelopeComparison::Equivalent) => later,
            (None, false, _, EnvelopeComparison::StateBytes) => {
                superseded
                    .tail_flags
                    .push(flags_only_group(scopes, indices, later).1);
                later
            }
            (Some(_), true, Some(keep), _) => {
                superseded.primary_indexed = superseded
                    .primary_indexed
                    .checked_add(envelopes_differing_from(
                        ctx,
                        scopes,
                        indices,
                        keep,
                        Some(histories),
                    )?)
                    .ok_or_else(count_overflow)?;
                keep
            }
            (None, false, Some(keep), _) => {
                superseded.primary_indexed = superseded
                    .primary_indexed
                    .checked_add(envelopes_differing_from(ctx, scopes, indices, keep, None)?)
                    .ok_or_else(count_overflow)?;
                keep
            }
            (None, false, None, EnvelopeComparison::TailFlags) => {
                let (carried, note) = flags_only_group(scopes, indices, later);
                superseded.tail_flags.push(note);
                carried_flags.extend(carried.map(|flags| (later, flags)));
                later
            }
            _ if all_without_references => {
                superseded.tail_flags.push(left_out(indices.len()));
                for index in indices {
                    admitted[*index] = false;
                }
                continue;
            }
            _ => {
                let resolving = bound.iter().map(|(index, _)| *index);
                let resolved = resolving.clone().collect::<HashSet<_>>();
                let keep = resolving
                    .max_by_key(|index| scopes[*index].byte_offset())
                    .unwrap_or(later);
                let envelope = |index: usize| ScopeEnvelopeFacts {
                    byte_offset: scopes[index].byte_offset(),
                    resolves: resolved.contains(&index),
                    tail: stored_tail(&scopes[index]),
                };
                let others = indices.iter().copied().filter(|index| *index != keep);
                superseded.assumed.push(AssumedScopeEnvelope {
                    scope: scopes[keep].id.clone(),
                    record_index: scopes[keep].record_index,
                    kept: envelope(keep),
                    others: others.map(envelope).collect(),
                });
                keep
            }
        };
        for index in indices {
            admitted[*index] = *index == keep;
        }
    }

    drop(groups);
    for (index, flags) in carried_flags {
        scopes[index].tail_flags = Some(flags);
    }

    let mut retained = Vec::new();
    for (index, scope) in std::mem::take(scopes).into_iter().enumerate() {
        if admitted[index] {
            retained.push(scope);
        }
    }
    *scopes = retained;
    Ok(superseded)
}

fn spell_tail_flags(flags: scope::DesignScopeTailFlags) -> String {
    let [first, second, third] = flags.stored_state();
    format!(
        "state={first}{second}{third}, no-result={}, rolled-back={}",
        flags.no_result, flags.rolled_back
    )
}

fn stored_tail(scope: &DesignParameterScope) -> String {
    match (scope.tail_flags, scope.companion_suppressed) {
        (Some(flags), _) => spell_tail_flags(flags),
        (None, Some(suppressed)) => {
            format!("companion suppression flag={}", u8::from(suppressed.value))
        }
        (None, None) => "none".to_owned(),
    }
}

fn flags_only_group(
    scopes: &[DesignParameterScope],
    indices: &[usize],
    keep: usize,
) -> (Option<scope::DesignScopeTailFlags>, String) {
    let kept = &scopes[keep];
    let kept_at = kept.byte_offset();
    let carried = match (kept.tail_flags, kept.companion_suppressed) {
        (Some(_), _) | (None, Some(_)) => None,
        (None, None) => indices
            .iter()
            .map(|index| &scopes[*index])
            .filter_map(|copy| {
                let at = copy.byte_offset();
                let flags = scope::DesignScopeTailFlags {
                    envelope_offset: Some(at),
                    ..copy.tail_flags?
                };
                flags.lie_within(kept).then_some((at, flags))
            })
            .max_by_key(|(at, _)| *at),
    };
    let values = |flags: Option<scope::DesignScopeTailFlags>, companion: Option<bool>| {
        (
            flags.map(|flags| (flags.stored_state(), flags.no_result, flags.rolled_back)),
            companion,
        )
    };
    let companion =
        |scope: &DesignParameterScope| scope.companion_suppressed.map(|flag| flag.value);
    let kept_flags = values(
        kept.tail_flags.or(carried.map(|(_, flags)| flags)),
        companion(kept),
    );
    let kept_clause = match (kept.tail_flags, carried) {
        (Some(_), _) => format!(
            "the decoder kept {} from its later envelope at byte {kept_at}",
            stored_tail(kept)
        ),
        (None, Some((at, flags))) => format!(
            "its later envelope at byte {kept_at} stores no tail state, so the decoder kept {} from the earlier envelope at byte {at}",
            spell_tail_flags(flags)
        ),
        (None, None) if kept.companion_suppressed.is_some() => format!(
            "the decoder kept {} from its later envelope at byte {kept_at}",
            stored_tail(kept)
        ),
        (None, None) => format!(
            "its later envelope at byte {kept_at} stores no tail state, and no earlier envelope stores it before that byte"
        ),
    };
    let differing = indices
        .iter()
        .filter(|index| **index != keep)
        .map(|index| &scopes[*index])
        .filter(|scope| values(scope.tail_flags, companion(scope)) != kept_flags)
        .map(|scope| format!("at byte {}, {}", scope.byte_offset(), stored_tail(scope)))
        .collect::<Vec<_>>();
    let others = if differing.is_empty() {
        String::new()
    } else {
        format!(
            " {} other envelope(s) store different flags, which were not decoded: {}.",
            differing.len(),
            differing.join("; ")
        )
    };
    let note = format!(
        "Feature scope {} (record {}): {kept_clause} (open item DR-1005).{others}",
        kept.id, kept.record_index
    );
    (carried.map(|(_, flags)| flags), note)
}

/// A record with several envelopes of which the file selects none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssumedScopeEnvelope {
    pub(crate) scope: String,
    pub(crate) record_index: u32,
    pub(crate) kept: ScopeEnvelopeFacts,
    pub(crate) others: Vec<ScopeEnvelopeFacts>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopeEnvelopeFacts {
    pub(crate) byte_offset: u64,
    /// Whether the envelope resolves to one ASM transition.
    pub(crate) resolves: bool,
    /// The tail flags that the envelope stores, as text.
    pub(crate) tail: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SupersededScopeEnvelopes {
    pub(crate) primary_indexed: usize,
    pub(crate) tail_flags: Vec<String>,
    pub(crate) assumed: Vec<AssumedScopeEnvelope>,
}

impl SupersededScopeEnvelopes {
    pub(crate) fn losses(&self) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
        let code = crate::loss::F3dLossCode::FeatureScopeEnvelopeSuperseded;
        let primary_indexed = (self.primary_indexed != 0).then(|| code.note(format!(
            "{} duplicate feature scope envelope(s) differ from the primary-indexed envelope of their record and were not decoded.",
            self.primary_indexed
        )));
        let assumed = self.assumed.iter().map(move |group| {
            let spell = |envelope: &ScopeEnvelopeFacts| {
                let transition = if envelope.resolves {
                    "resolves to one ASM transition"
                } else {
                    "does not resolve to one ASM transition"
                };
                format!(
                    "at byte {} ({transition}; tail flags: {})",
                    envelope.byte_offset, envelope.tail
                )
            };
            let others = group.others.iter().map(spell).collect::<Vec<_>>();
            code.note(format!(
                "{} (record {}) has several envelopes, and neither one ASM transition nor one primary record frame selects one. The envelope {} is assumed, with the tail flags that it stores; not decoded: {} (DR-1005).",
                group.scope,
                group.record_index,
                spell(&group.kept),
                others.join("; ")
            ))
        });
        let tail_flags = self.tail_flags.iter();
        let tail_flags = tail_flags.map(move |note| code.note(note.clone()));
        primary_indexed.into_iter().chain(tail_flags).chain(assumed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EnvelopeComparison {
    Equivalent,
    StateBytes,
    TailFlags,
    Different,
}

fn envelopes_differing_from(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scopes: &[DesignParameterScope],
    indices: &[usize],
    keep: usize,
    histories: Option<&[cadmpeg_f3d_native::history_records::AsmHistory]>,
) -> Result<usize, CodecError> {
    let states = |index: usize| {
        let scope = &scopes[index];
        histories.map(|histories| {
            (
                scope.history_state_id(),
                cadmpeg_f3d_native::history_records::states::header_scope_previous_history_state_id(
                    scope, histories,
                ),
            )
        })
    };
    let mut differing = 0_usize;
    for &index in indices {
        if index != keep
            && (states(index) != states(keep)
                || compare_scope_variant_payloads(ctx, &scopes[keep], &scopes[index])?
                    != EnvelopeComparison::Equivalent)
        {
            differing = differing.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("Design scope envelope count overflows".into())
            })?;
        }
    }
    Ok(differing)
}

fn compare_scope_variant_payloads(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    left: &DesignParameterScope,
    right: &DesignParameterScope,
) -> Result<EnvelopeComparison, CodecError> {
    let scales = [left, right].map(DesignParameterScope::scale_operation);
    let (Ok(mut left), Ok(mut right)) = (
        cadmpeg_core::serde_erase::to_json_value(left),
        cadmpeg_core::serde_erase::to_json_value(right),
    ) else {
        return Ok(EnvelopeComparison::Different);
    };
    for (value, scale) in [&mut left, &mut right].into_iter().zip(scales) {
        strip_scope_variant_provenance(ctx, value, true)?;
        let stored = value.get_mut("scale_operation");
        if let (Some(scale), Some(serde_json::Value::Object(stored))) = (scale, stored) {
            let assumed = scale.assumed_beside_plain_group.into();
            stored.insert("assumed_layout".to_owned(), assumed);
        }
    }
    if left == right {
        return Ok(EnvelopeComparison::Equivalent);
    }
    for value in [&mut left, &mut right] {
        if let Some(serde_json::Value::Object(flags)) = value.get_mut("tail_flags") {
            flags.remove("suppression");
            flags.remove("unevaluated");
            flags.remove("wide_state");
        }
        if let serde_json::Value::Object(fields) = value {
            fields.remove("companion_suppressed");
        }
    }
    if left == right {
        return Ok(EnvelopeComparison::StateBytes);
    }
    for value in [&mut left, &mut right] {
        if let serde_json::Value::Object(fields) = value {
            fields.remove("tail_flags");
        }
    }
    Ok(if left == right {
        EnvelopeComparison::TailFlags
    } else {
        EnvelopeComparison::Different
    })
}

/// Whether a field of a decoded record states where or in which frame a value
/// is stored, not the value. A record states a position as an unsigned integer
/// and a stored distance as a real number, alone or in a carrier, so the value
/// of an `offset` field says which of the two it is.
fn states_place(key: &str, value: &serde_json::Value) -> bool {
    fn is_position(value: &serde_json::Value) -> bool {
        value.is_null()
            || value.is_u64()
            || value
                .as_array()
                .is_some_and(|positions| positions.iter().all(is_position))
    }
    let named = |names: &[&str]| {
        names.iter().any(|name| {
            key.strip_suffix(name)
                .is_some_and(|head| head.is_empty() || head.ends_with('_'))
        })
    };
    matches!(key, "prefix_end" | "start_frame_end")
        || named(&["class_tag", "frame_length", "tail_length"])
        || (named(&["offset", "offsets"]) && is_position(value))
}

fn strip_scope_variant_provenance(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    value: &mut serde_json::Value,
    top_level: bool,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("f3d scope variant provenance depth")?;
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                strip_scope_variant_provenance(ctx, item, false)?;
            }
        }
        serde_json::Value::Object(fields) => {
            fields.retain(|key, value| {
                let version = matches!(
                    key.as_str(),
                    "id" | "source_kind" | "history_state_id" | "previous_history_state_id"
                );
                !(states_place(key, value) || (top_level && version))
            });
            for field in fields.values_mut() {
                strip_scope_variant_provenance(ctx, field, false)?;
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
    Ok(())
}

pub(in crate::design::decode) fn payload_prologue(
    bytes: &[u8],
    at: usize,
    end: usize,
) -> Option<usize> {
    Some(PropertyBlock::read(bytes.get(..end)?, at.checked_add(1)?)?.end())
}

pub(super) fn parameter_scope_candidate_headers(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
) -> Result<Vec<RecordFrame>, CodecError> {
    let mut headers = Vec::new();
    for (record_index, offsets) in records.records() {
        for at in offsets.windows(2).map(|pair| &pair[0]) {
            let Some((class_tag, _)) =
                lp_ascii_filtered_view(bytes, *at, 3..=3, u8::is_ascii_digit)
            else {
                continue;
            };
            let Ok(class_tag) = crate::design::decode::text::class_tag_from_view(class_tag) else {
                continue;
            };
            let byte_offset = u64::try_from(*at)
                .map_err(|_| CodecError::malformed("f3d Design scope header offset exceeds u64"))?;

            headers.push(RecordFrame {
                record_index,
                class_tag,
                byte_offset,
            });
        }
    }
    Ok(headers)
}

/// Whether a reference table counted at `count_at`, holding `count` entries of
/// `stride` bytes, ends exactly at `end`. The scan reads a count at every
/// offset, so most counts are arbitrary bytes: one whose table would not fit
/// the address space (on a 32-bit target `count * stride` overflows for any
/// large value) is not this table, and must not end the whole scope parse.
pub(super) fn reference_table_ends_at(
    count_at: usize,
    count: usize,
    stride: usize,
    end: usize,
) -> bool {
    count != 0
        && count
            .checked_mul(stride)
            .and_then(|length| count_at.checked_add(4)?.checked_add(length))
            == Some(end)
}

fn scope_reference_table_ends_at(
    kind: &str,
    start: usize,
    count_at: usize,
    count: usize,
    stride: usize,
    end: usize,
) -> bool {
    reference_table_ends_at(count_at, count, stride, end)
        || kind == "MoveFace"
            && count == 0
            && count_at.checked_add(4) == Some(end)
            && [
                crate::layout::move_face_marker_zero_prologue::REFERENCE_COUNT,
                crate::layout::move_face_marker_one_prologue::REFERENCE_COUNT,
            ]
            .into_iter()
            .any(|offset| start.checked_add(offset) == Some(count_at))
}

/// The bytes from the GUID count of a scope to its reference count: the
/// count, 36 code units and three zero bytes.
const GUID_TO_REFERENCE_COUNT: usize = 4 + 2 * 36 + 3;

/// Whether `count_at` is the zero reference count of a `Fillet` scope without a
/// set: it stands three zero bytes after the GUID of the scope.
fn empty_fillet_table_at(bytes: &[u8], count_at: usize) -> bool {
    let guid_end = count_at
        .checked_sub(GUID_TO_REFERENCE_COUNT)
        .and_then(|at| crate::design::decode::text::fixed_guid_end(bytes, at));
    View::u32_le_at(bytes, count_at) == Some(0)
        && guid_end.is_some_and(|end| zeros_in(bytes, end..count_at))
}

/// The associated-reference count and closing-reference presence of an
/// `Assemble` scope tail longer than the 88-byte fixed form: each associated
/// reference adds eleven bytes, and a closing reference to the scope adds ten
/// (its eleven bytes replace one of the two closing zero bytes).
pub(super) const FIXED_TAIL_SECOND_REFERENCE: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeTailForm {
    Fixed,
    Named,
    /// The 76-byte fixed tail with its three references in the typed spelling.
    TypedFixed,
    TypedExtended,
}

fn unparsed_rigid_group_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    byte_offset: u64,
) -> Option<(usize, usize)> {
    use crate::layout::assembly_alternate_rigid_group_prefix as alternate;
    use crate::layout::assembly_rigid_as_built_scope as ordinary;
    let start = usize::try_from(byte_offset).ok()?;
    let paired =
        records.first_at_or_after(start.checked_add(ordinary::ZERO_RUN_8)?, record_index)?;
    let stride = const { ordinary::SECOND_LOCATOR_REFERENCE - ordinary::FIRST_LOCATOR_REFERENCE };
    let typed_tail = const {
        crate::layout::assembly_typed_rigid_group_scope::LEN
            - crate::layout::assembly_typed_rigid_group_scope::SCOPE_TAIL
    };
    let known_tail = OrdinaryRigidGroupTail::lengths()
        .chain([typed_tail])
        .find_map(|tail_length| {
            let kind_end = paired.checked_sub(tail_length)?;
            let kind_at = kind_end.checked_sub(const { ordinary::SCOPE_TAIL - ordinary::KIND })?;
            let table =
                kind_at.checked_sub(const { ordinary::KIND - ordinary::REFERENCE_COUNT })?;
            if table < start.checked_add(ordinary::ZERO_RUN_8)?
                || View::u32_le_at(bytes, table)? != 0
            {
                return None;
            }
            let (kind, end) = lp_utf16_bounded(bytes.get(..paired)?, kind_at, 8..=8)?;
            if kind != "As-built" || end != kind_end {
                return None;
            }
            let guid_at = kind_at.checked_sub(
                const {
                    ordinary::KIND
                        - ordinary::JOINT_REFERENCE
                        - (ordinary::SECOND_LOCATOR_REFERENCE - ordinary::FIRST_LOCATOR_REFERENCE)
                },
            )?;
            let guid_end = crate::design::decode::text::fixed_guid_end(bytes, guid_at)?;
            let padding = const { ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150 };
            (guid_end.checked_add(padding)? == table && zeros_in(bytes, guid_end..table))
                .then_some(tail_length)
        });
    if let Some(tail_length) = known_tail {
        return Some((tail_length, paired));
    }
    let prologue_shift = if cadmpeg_f3d_native::bytes::local_reference_target(
        bytes,
        start.checked_add(ordinary::PATHLESS_LOCATOR_REFERENCE)?,
        false,
    )
    .is_some()
    {
        0_usize
    } else if cadmpeg_f3d_native::bytes::local_reference_target(
        bytes,
        start.checked_add(alternate::PATHLESS_LOCATOR_REFERENCE)?,
        false,
    )
    .is_some()
    {
        const { alternate::PATHLESS_LOCATOR_REFERENCE - ordinary::PATHLESS_LOCATOR_REFERENCE }
    } else {
        return None;
    };
    let first = start
        .checked_add(ordinary::FIRST_LOCATOR_REFERENCE)?
        .checked_add(prologue_shift)?;
    let members = cadmpeg_core::decode::bounded_len(
        u64::from(View::u32_le_at(
            bytes,
            start
                .checked_add(ordinary::LOCATOR_COUNT)?
                .checked_add(prologue_shift)?,
        )?),
        stride,
        paired.checked_sub(first)?,
    )?;
    let shift = members
        .checked_sub(2)?
        .checked_mul(stride)?
        .checked_add(prologue_shift)?;
    let kind_at = start.checked_add(ordinary::KIND)?.checked_add(shift)?;
    let (kind, kind_end) = lp_utf16_bounded(bytes.get(..paired)?, kind_at, 8..=8)?;
    if kind != "As-built" || View::u32_le_at(bytes, kind_end)? == 0 {
        return None;
    }
    let target = |at| {
        cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, false)
            .is_some_and(|value| value != 0)
    };
    let table = start
        .checked_add(ordinary::REFERENCE_COUNT)?
        .checked_add(shift)?;
    let joint = start
        .checked_add(ordinary::JOINT_REFERENCE)?
        .checked_add(shift)?;
    if !target(
        start
            .checked_add(ordinary::PATHLESS_LOCATOR_REFERENCE)?
            .checked_add(prologue_shift)?,
    ) || !zeros_in(
        bytes,
        start
            .checked_add(ordinary::ZERO_RUN_33)?
            .checked_add(prologue_shift)?
            ..start
                .checked_add(ordinary::LOCATOR_COUNT)?
                .checked_add(prologue_shift)?,
    ) || (0_usize..members).any(|member| {
        member
            .checked_mul(stride)
            .and_then(|delta| first.checked_add(delta))
            .is_none_or(|at| !target(at))
    }) || !target(joint)
        || crate::design::decode::text::fixed_guid_end(bytes, joint.checked_add(stride)?)?
            .checked_add(const { ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150 })?
            != table
        || !zeros_in(
            bytes,
            start
                .checked_add(ordinary::ZERO_RUN_150)?
                .checked_add(shift)?..table,
        )
        || View::u32_le_at(bytes, table)? != 0
    {
        return None;
    }
    Some((paired.checked_sub(kind_end)?, paired))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TailStateAt {
    pub(super) state: usize,
    pub(super) flags: usize,
}

/// The layout of the item tails and the occurrence relations of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::design::decode) enum ItemForm {
    /// Tails of 76 bytes, or of 196 bytes with typed references, and relations
    /// of 57 bytes, or of 177 bytes with typed references.
    Unslotted,
    /// Tails of 77 bytes, relations of 57 bytes.
    Slotted,
    /// Tails of 78 bytes, relations of 58 bytes.
    Marked,
}

impl ItemForm {
    pub(in crate::design::decode) fn of(meta: &crate::metastream::MetaStream) -> Option<Self> {
        let version = |guid: &str| {
            crate::metastream::sole_type_version(
                meta.types
                    .iter()
                    .map(|row| (row.module.as_str(), row.type_guid.as_str(), row.version)),
                (
                    guid,
                    Some(cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION),
                ),
            )
        };
        match (
            version(super::position::OPERATION_BASE_TYPE_GUID)?,
            version(crate::design::decode::scope_tables::SCOPE_MEMBER_TYPE)?,
        ) {
            (3, 1) => Some(Self::Unslotted),
            (4, 1) => Some(Self::Slotted),
            (4, 2) => Some(Self::Marked),
            _ => None,
        }
    }
}

/// The timeline state of a feature item tail of the form `form` that starts
/// at `kind_end` and ends at the paired header `paired_at`.
pub(in crate::design::decode) fn item_tail_flags(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    form: ItemForm,
) -> Option<scope::DesignScopeTailFlags> {
    let tail = bytes.get(kind_end..paired_at)?;
    let label = tail_label(tail, 0).map_or(0, |(label, _)| label.encode_utf16().count());
    let plain = |length: usize| {
        (label
            .checked_mul(2)
            .and_then(|label_bytes| length.checked_add(label_bytes))
            == Some(tail.len()))
        .then(|| plain_scope_tail(bytes, kind_end, paired_at, None))
        .flatten()
        .map(|tail| tail.state)
    };
    let at = match form {
        ItemForm::Unslotted => typed_scope_tail(bytes, kind_end, paired_at, false, label)
            .or_else(|| unslotted_scope_tail(tail, label)),
        ItemForm::Slotted => plain(const { crate::layout::unslotted_item_tail::LEN + 1 }),
        ItemForm::Marked => plain(named_tail::LEN),
    }?;
    scope::DesignScopeTailFlags::read(
        bytes,
        kind_end.checked_add(at.state)?,
        kind_end.checked_add(at.flags)?,
    )
}

/// Whether an item tail of one of the known forms fills `kind_end..paired_at`.
pub(super) fn is_item_tail(bytes: &[u8], kind_end: usize, paired_at: usize) -> bool {
    [ItemForm::Unslotted, ItemForm::Slotted, ItemForm::Marked]
        .into_iter()
        .any(|form| item_tail_flags(bytes, kind_end, paired_at, form).is_some())
}

/// The timeline state offsets of the 76-byte tail, which is the plain 77-byte
/// form without the zero byte of its null reference slot, after a custom label
/// of `label` code units.
fn unslotted_scope_tail(tail: &[u8], label: usize) -> Option<TailStateAt> {
    use crate::layout::unslotted_item_tail as unslotted;
    let label_bytes = label.checked_mul(2)?;
    if tail.len() != unslotted::LEN.checked_add(label_bytes)? {
        return None;
    }
    let (before, after) =
        tail.split_at(unslotted::PREVIOUS_HISTORY_STATE_ID.checked_add(label_bytes)?);
    let slotted = [before, &[0], after].concat();
    let mut at = plain_scope_tail(&slotted, 0, slotted.len(), None)?.state;
    at.flags = at.flags.checked_sub(1)?;
    Some(at)
}

/// The timeline state offsets of the tail of a `Base Feature` scope that a paste
/// object owns. A reference to the object stands in the null reference slot that
/// ends the 76-byte tail.
fn paste_owned_scope_tail(tail: &[u8]) -> Option<TailStateAt> {
    const CLOSING: usize = crate::layout::unslotted_item_tail::LEN - 2;
    if tail.len() != PASTE_OWNED_TAIL_LENGTH {
        return None;
    }
    let mut end = CLOSING;
    plain_reference(tail, &mut end)?;
    if tail.get(end..)? != [0] {
        return None;
    }
    unslotted_scope_tail(&[tail.get(..CLOSING)?, &[0; 2]].concat(), 0)
}

/// The timeline state offsets of a typed-reference tail in the 196-byte form,
/// or the Assemble form with one more typed reference. A typed reference can
/// stand in the null reference slot that ends either form.
fn typed_scope_tail(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    extended: bool,
    label_units: usize,
) -> Option<TailStateAt> {
    use cadmpeg_f3d_native::bytes::typed_local_reference_target as target;
    let tail = bytes.get(kind_end..paired_at)?;
    let label = label_units.checked_mul(2)?;
    let first = typed_tail::FIRST_REFERENCE.checked_add(label)?;
    let shift = label.checked_add(
        usize::from(extended).checked_mul(cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN)?,
    )?;
    let state_bytes = typed_tail::STATE_BYTES.checked_add(label)?;
    let counts = if label_units == 0 {
        tail.get(typed_tail::ZERO_WORD..typed_tail::STATE_BYTES)? == [0; 12]
    } else {
        let zero_count = typed_tail::ZERO_COUNT.checked_add(label)?;
        tail_label(tail, 0)?.1 == zero_count && tail.get(zero_count..state_bytes)? == [0; 4]
    };
    let state = tail.get(state_bytes..first)?;
    let no_result_at = typed_tail::NO_RESULT_FLAG.checked_add(shift)?;
    let no_result = *tail.get(no_result_at)?;
    let rolled_back = *tail.get(typed_tail::ROLLED_BACK_FLAG.checked_add(shift)?)?;
    let closing = typed_tail::THIRD_ZERO_RUN_2.checked_add(shift)?;
    let base_len = typed_tail::LEN.checked_add(shift)?;
    let closed = if tail.len() == base_len {
        tail.get(closing..)? == [0; 2]
    } else {
        tail.len() == base_len.checked_add(TYPED_CLOSING_REFERENCE_EXTRA)?
            && target(tail, closing).is_some()
            && tail.last() == Some(&0)
    };
    (closed
        && counts
        && no_result <= 1
        && rolled_back <= 1
        && (no_result == 1 || state == [0; 3])
        && target(tail, first).is_some()
        && (!extended
            || target(
                tail,
                typed_tail::PREVIOUS_HISTORY_STATE_ID.checked_add(label)?,
            )
            .is_some())
        && target(tail, typed_tail::SECOND_REFERENCE.checked_add(shift)?).is_some()
        && target(tail, typed_tail::THIRD_REFERENCE.checked_add(shift)?).is_some())
    .then_some(TailStateAt {
        state: state_bytes,
        flags: no_result_at,
    })
}

const SCOPE_NAME_SCAN_LEN: usize =
    typed_tail::LEN + cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN + 2 * 256 + 4 + 2 * 256;

#[cfg(test)]
pub(crate) fn parse_parameter_scope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
    byte_offset: u64,
) -> Result<Option<DesignParameterScope>, CodecError> {
    parse_parameter_scope_with_type_guid(bytes, records, record_index, class_tag, byte_offset, None)
}

pub(in crate::design::decode) fn parse_parameter_scope_with_type_guid(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
    byte_offset: u64,
    type_guid: Option<&str>,
) -> Result<Option<DesignParameterScope>, CodecError> {
    parse_registered_parameter_scope(
        bytes,
        records,
        record_index,
        class_tag,
        byte_offset,
        type_guid,
        None,
    )
    .map(|parsed| parsed.map(|parsed| parsed.scope))
}

struct ParsedScope {
    scope: DesignParameterScope,
    /// Why no layout reads the prologue of an Extrude scope.
    extrude_loss: Option<cadmpeg_ir::report::loss::LossNote>,
}

/// The joint that the `Assemble` scope record at `at` names, when the grammar
/// of its type version reads it.
fn stated_joint(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    record: u32,
    at: usize,
) -> Option<u32> {
    let class_tag = exact_indexed_header_at(bytes, at, record)?;
    let parsed = parse_registered_parameter_scope(
        bytes,
        records,
        record,
        &class_tag.to_owned().try_into().ok()?,
        u64_from_index(at),
        Some(types.get(u64::from(record))?.0),
        None,
    )
    .ok()??;
    super::assembly_v3::parse(bytes, &parsed.scope, types).map(|grammar| grammar.joint)
}

fn parse_registered_parameter_scope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
    byte_offset: u64,
    type_guid: Option<&str>,
    operation_base: Option<u32>,
) -> Result<Option<ParsedScope>, CodecError> {
    (|| {
        let start = usize::try_from(byte_offset).ok()?;
        let table_start = start.checked_add(11)?;
        let paired_at = records.first_at_or_after(table_start, record_index)?;
        let paste_prefix = type_guid
            .and_then(|guid| family::paste_scope_prefix(guid, bytes.get(..paired_at)?, start));
        let paste_table_at = paste_prefix.as_ref().map(|(table_at, _)| *table_at);
        let type_family = type_guid
            .and_then(family::from_type_guid)
            .or_else(|| paste_prefix.map(|(_, family)| family));
        let registered_boundary_fill = type_family == Some(scope::DesignFeatureKind::BoundaryFill);
        let registered_assemble = type_guid
            .is_some_and(|guid| guid.eq_ignore_ascii_case(super::assembly_v3::TYPE_GUID))
            .then_some(record_index);
        let (paired_class_tag, _) =
            lp_ascii_filtered_view(bytes, paired_at, 3..=3, u8::is_ascii_digit)?;
        let mut fixed_candidate = None;
        let mut fixed_ambiguous = false;
        let mut named_candidate = None;
        let mut named_ambiguous = false;
        let kind_scan_end = paired_at.checked_sub(72)?;
        let kind_offsets = (table_start..paired_at)
            .rev()
            .take(SCOPE_NAME_SCAN_LEN)
            .rev()
            .take_while(|at| *at < kind_scan_end);
        let move_face_frame = type_family.as_ref().map_or_else(
            || {
                kind_offsets.clone().any(|at| {
                    cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
                        bytes,
                        at,
                        1..=256,
                        Utf16Controls::Reject,
                    )
                    .is_some_and(|(kind_view, _)| {
                        let kind = kind_view.to_owned_string();
                        scope_feature_kind(&kind, None) == Some(scope::DesignFeatureKind::MoveFace)
                    })
                })
            },
            |family| *family == scope::DesignFeatureKind::MoveFace,
        );
        for at in kind_offsets {
            let Some((kind_view, kind_end)) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
                bytes,
                at,
                1..=256,
                Utf16Controls::Reject,
            ) else {
                continue;
            };
            let Some(tail_length) = paired_at.checked_sub(kind_end) else {
                continue;
            };
            let kind = kind_view.to_owned_string();
            let selected = scope_feature_kind(&kind, type_family.as_ref());
            if kind == super::position::NULL_GUID
                && selected
                    .as_ref()
                    .is_some_and(|kind| kind.as_str() == super::position::KIND)
            {
                continue;
            }
            // The GUID of a `Fillet` without a set stands as far from the end
            // of the scope as the name in a 104-byte tail.
            if at
                .checked_add(GUID_TO_REFERENCE_COUNT)
                .is_some_and(|count_at| empty_fillet_table_at(bytes, count_at))
            {
                continue;
            }
            let kind = selected
                .as_ref()
                .map_or(kind.as_str(), scope::DesignFeatureKind::as_str);
            if move_face_frame
                && at.checked_sub(4).is_none_or(|end| {
                    !(table_start..end).any(|count_at| {
                        View::u32_le_at(bytes, count_at)
                            .and_then(|count| usize::try_from(count).ok())
                            .is_some_and(|count| {
                                [11, cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN]
                                    .into_iter()
                                    .any(|stride| {
                                        scope_reference_table_ends_at(
                                            kind, start, count_at, count, stride, end,
                                        )
                                    })
                            })
                    })
                })
            {
                continue;
            }
            let fixed_tail = common_scope_tail_length(tail_length)
                || (kind == "Canvas"
                    && (exact_canvas_scope_tail(bytes.get(kind_end..paired_at)?, record_index)
                        || exact_typed_canvas_scope_tail(bytes.get(kind_end..paired_at)?)));
            let fixed_tail = fixed_tail
                || (kind == "Hole"
                    && reciprocal_hole_tail(bytes.get(kind_end..paired_at)?, record_index)
                        .is_some())
                || (selected == Some(scope::DesignFeatureKind::BaseFeature)
                    && paste_owned_scope_tail(bytes.get(kind_end..paired_at)?).is_some());
            if fixed_tail
                && fixed_candidate
                    .replace((at, kind_end, tail_length, ScopeTailForm::Fixed, 0))
                    .is_some()
            {
                fixed_ambiguous = true;
            }
            // A custom label sits after the ordinal and zero word of any tail
            // form and moves every later offset by two bytes per code unit.
            let label_units = tail_label(bytes.get(..paired_at)?, kind_end)
                .map_or(0, |(label, _)| label.encode_utf16().count());
            let Some(unlabeled_length) = label_units
                .checked_mul(2)
                .and_then(|label_bytes| tail_length.checked_sub(label_bytes))
            else {
                continue;
            };
            if kind != "Canvas"
                && typed_scope_previous_history_offset(kind, unlabeled_length).is_some()
            {
                let extended = unlabeled_length
                    == const {
                        typed_tail::LEN + cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN
                    };
                let form = if extended {
                    ScopeTailForm::TypedExtended
                } else {
                    ScopeTailForm::TypedFixed
                };
                if typed_scope_tail(bytes, kind_end, paired_at, extended, label_units).is_some()
                    && fixed_candidate
                        .replace((at, kind_end, tail_length, form, label_units))
                        .is_some()
                {
                    fixed_ambiguous = true;
                }
            }
            let extended_named =
                kind == "Combine" || (registered_boundary_fill && kind == "BoundaryFill");
            let named_tail = label_units > 0
                && (plain_scope_tail(bytes, kind_end, paired_at, None).is_some_and(|tail| {
                    extended_named
                        || tail.references.associated.is_empty()
                            && tail.references.closing.is_none()
                }) || (kind == "Hole"
                    && named_reciprocal_hole_history(
                        bytes.get(kind_end..paired_at)?,
                        record_index,
                    )
                    .is_some()));
            let named_tail = named_tail
                || (kind == "Assemble"
                    && label_units == 0
                    && !fixed_tail
                    && tail_length <= 590
                    && plain_scope_tail(bytes, kind_end, paired_at, registered_assemble)
                        .is_some_and(|tail| {
                            tail.references.extra_bytes().is_some_and(|extra| extra > 0)
                        }));
            if named_tail
                && named_candidate
                    .replace((at, kind_end, tail_length, ScopeTailForm::Named, label_units))
                    .is_some()
            {
                named_ambiguous = true;
            }
        }
        let candidate = if named_ambiguous {
            None
        } else if named_candidate.is_some() {
            named_candidate
        } else if fixed_ambiguous {
            None
        } else {
            fixed_candidate
        };
        let (kind_at, kind_end, tail_length, tail_form, label_units) = candidate?;
        let (kind_text, confirmed_kind_end) = lp_utf16_bounded(bytes, kind_at, 1..=256)?;
        if confirmed_kind_end != kind_end {
            return None;
        }
        let type_family = type_family.filter(|_| {
            paste_table_at
                .is_none_or(|table_at| table_at.checked_add(const { 4 + 11 + 4 }) == Some(kind_at))
        });
        let kind = scope_feature_kind(&kind_text, type_family.as_ref())?;
        let source_kind =
            (kind_text != kind.as_str() || kind.is_selected_by_type()).then_some(kind_text);
        let label_bytes = label_units.checked_mul(2)?;
        let label = if label_units > 0 {
            let (value, _) = tail_label(bytes.get(..paired_at)?, kind_end)?;
            Some(cadmpeg_f3d_native::records::identity::Located {
                value,
                offset: u64::try_from(
                    kind_end.checked_add(const { named_tail::LABEL_LENGTH + 4 })?,
                )
                .ok()?,
            })
        } else {
            None
        };
        let named = (tail_form == ScopeTailForm::Named)
            .then(|| plain_scope_tail(bytes, kind_end, paired_at, registered_assemble))
            .flatten();
        let reference_table_end = kind_at.checked_sub(4)?;
        let feature_ordinal = std::num::NonZeroU32::new(View::u32_le_at(bytes, kind_end)?)?;
        let history_state_id_offset = reference_table_end;
        let history_state_id = match View::u32_le_at(bytes, history_state_id_offset)? {
            u32::MAX => None,
            state_id => Some(i64::from(state_id)),
        };
        let typed_canvas =
            kind == scope::DesignFeatureKind::Canvas && tail_length == typed_canvas_tail::LEN;
        let typed_references = matches!(
            tail_form,
            ScopeTailForm::TypedFixed | ScopeTailForm::TypedExtended
        ) || typed_canvas;
        let stride = local_reference_len(typed_references);
        let mut reference_table = None;
        for count_at in table_start..reference_table_end {
            let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
            let empty_position_table = kind.as_str() == super::position::KIND
                && history_state_id.is_none()
                && count_at.checked_add(4) == Some(reference_table_end)
                && super::position::empty_reference_table_at(bytes, count_at, operation_base);
            let empty_fillet_table = kind == scope::DesignFeatureKind::Fillet
                && history_state_id.is_none()
                && count_at.checked_add(4) == Some(reference_table_end)
                && empty_fillet_table_at(bytes, count_at);
            if !empty_position_table
                && !empty_fillet_table
                && !scope_reference_table_ends_at(
                    kind.as_str(),
                    start,
                    count_at,
                    count,
                    stride,
                    reference_table_end,
                )
            {
                continue;
            }
            let run = if typed_canvas {
                typed_canvas_references(bytes, count_at)
            } else {
                located_references_at(bytes, count_at, typed_references).map(|(run, _)| run)
            };
            let Some(run) = run else {
                continue;
            };
            let (members, offsets) = run
                .into_iter()
                .map(|member| (member.value, member.offset))
                .unzip::<_, _, Vec<_>, Vec<_>>();
            if reference_table
                .replace((count_at, members, offsets))
                .is_some()
            {
                return None;
            }
        }
        if reference_table.is_none() && kind == scope::DesignFeatureKind::AsBuilt {
            use crate::layout::assembly_rigid_as_built_scope as ordinary;
            let guid_padding = const { ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150 };
            let frame_length = u64::try_from(paired_at.checked_sub(start)?).ok()?;
            let layout = RigidGroupLayout::new(frame_length, u64::try_from(tail_length).ok()?)?;
            let typed = layout.stride == cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN;
            if !typed && OrdinaryRigidGroupTail::read(bytes.get(kind_end..paired_at)?).is_none() {
                return None;
            }
            let target = |at| {
                cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed)
                    .filter(|target| *target != 0)
            };
            let pathless_at = start.checked_add(layout.pathless_reference)?;
            let count_at = start.checked_add(layout.empty_table)?;
            let (locators, members_end) =
                located_references_at(bytes, start.checked_add(layout.count_at)?, typed)?;
            if !layout.prologue_matches(View::over_retained(bytes.get(start..paired_at)?))
                || target(pathless_at).is_none()
                || bytes.get(
                    pathless_at.checked_add(layout.stride)?..start.checked_add(layout.count_at)?,
                )? != [0; 4]
                || locators.len() != layout.members
                || locators.iter().any(|locator| locator.value == 0)
                || target(members_end).is_none()
                || crate::design::decode::text::fixed_guid_end(
                    bytes,
                    members_end.checked_add(layout.stride)?,
                )?
                .checked_add(guid_padding)?
                    != count_at
                || !zeros_in(bytes, count_at.checked_sub(guid_padding)?..count_at)
                || count_at.checked_add(4)? != reference_table_end
                || View::u32_le_at(bytes, count_at)? != 0
            {
                return None;
            }
            reference_table = Some((count_at, Vec::new(), Vec::new()));
        }
        let reference_table = reference_table?;
        let (reference_count_at, reference_members, reference_member_offsets) = &reference_table;
        let tail = bytes.get(kind_end..paired_at)?;
        let thread_companion = (kind == scope::DesignFeatureKind::Thread
            && tail_form == ScopeTailForm::Fixed)
            .then(|| super::thread::hole_companion_tail(tail, record_index))
            .flatten();
        let reciprocal_hole_history = match (&kind, tail_form) {
            (scope::DesignFeatureKind::Hole, ScopeTailForm::Named) => {
                named_reciprocal_hole_history(tail, record_index)
            }
            (scope::DesignFeatureKind::Hole, ScopeTailForm::Fixed) => {
                reciprocal_hole_tail(tail, record_index)
            }
            _ => None,
        };
        let companion_history = reciprocal_hole_history
            .or_else(|| thread_companion.map(|companion| companion.previous_history_state));
        let previous_history_state_id_offset = companion_history
            .or_else(|| match tail_form {
                ScopeTailForm::Named => named.as_ref().map(|named| named.previous_history_state_id),
                ScopeTailForm::TypedFixed | ScopeTailForm::TypedExtended => {
                    typed_scope_previous_history_offset(
                        kind.as_str(),
                        tail_length.checked_sub(label_bytes)?,
                    )?
                    .checked_add(label_bytes)
                }
                ScopeTailForm::Fixed
                    if kind == scope::DesignFeatureKind::AsBuilt
                        && reference_members.is_empty() =>
                {
                    OrdinaryRigidGroupTail::read(tail).map(|tail| tail.previous_history)
                }
                ScopeTailForm::Fixed => fixed_tail_previous_history_offset(
                    kind.as_str(),
                    tail_length,
                    tail.get(FIXED_TAIL_SECOND_REFERENCE) == Some(&1),
                ),
            })
            .and_then(|offset| kind_end.checked_add(offset));
        let tail_flags = match tail_form {
            _ if companion_history.is_some() => None,
            ScopeTailForm::Named => named.as_ref().map(|named| named.state),
            ScopeTailForm::TypedFixed | ScopeTailForm::TypedExtended => typed_scope_tail(
                bytes,
                kind_end,
                paired_at,
                tail_form == ScopeTailForm::TypedExtended,
                label_units,
            ),
            ScopeTailForm::Fixed
                if kind == scope::DesignFeatureKind::AsBuilt && reference_members.is_empty() =>
            {
                OrdinaryRigidGroupTail::read(tail)
                    .map(|layout| {
                        let (state, flags) = layout.state_and_flags();
                        TailStateAt { state, flags }
                    })
                    .or_else(|| {
                        plain_scope_tail(bytes, kind_end, paired_at, None).map(|plain| plain.state)
                    })
            }
            ScopeTailForm::Fixed => plain_scope_tail(bytes, kind_end, paired_at, None)
                .map(|plain| plain.state)
                .or_else(|| paste_owned_scope_tail(tail))
                .or_else(|| {
                    end_anchored_scope_tail(
                        bytes,
                        kind_end,
                        paired_at,
                        matches!(class_tag.as_str(), "441" | "391" | "369" | "413" | "440")
                            || kind == scope::DesignFeatureKind::Mirror,
                    )
                }),
        }
        .and_then(|at| {
            let state = kind_end.checked_add(at.state)?;
            let flags = kind_end.checked_add(at.flags)?;
            scope::DesignScopeTailFlags::read(bytes, state, flags)
        });
        let named_references = named
            .map(|named| named.references)
            .filter(|references| references.extra_bytes().is_some_and(|extra| extra > 0));
        let previous_history_state_id = previous_history_state_id_offset.and_then(|offset| {
            match View::u32_le_at(bytes, offset)? {
                u32::MAX => None,
                state_id => Some(i64::from(state_id)),
            }
        });
        let reverse_normal_operation = if kind == scope::DesignFeatureKind::ReverseNormal {
            super::reverse_normal::reverse_normal_operation(
                bytes,
                start,
                *reference_count_at,
                reference_members,
            )
        } else {
            None
        };
        let surface_stitch_operation = if kind == scope::DesignFeatureKind::SurfaceStitch {
            exact_surface_stitch_operation(bytes, records, record_index, reference_members)
        } else {
            None
        };
        let surface_patch_boundaries = if kind == scope::DesignFeatureKind::SurfacePatch {
            crate::design::decode::patch::surface_patch_boundaries(
                bytes,
                records,
                reference_members,
            )
        } else {
            Vec::new()
        };
        let base_flange_operation = if kind == scope::DesignFeatureKind::BaseFlange {
            exact_base_flange_operation(bytes, start, paired_at, reference_members)
        } else {
            None
        };
        let edge_flange_operation = if kind == scope::DesignFeatureKind::EdgeFlange {
            exact_edge_flange_operation(
                bytes,
                start,
                paired_at,
                class_tag.as_str(),
                paired_class_tag,
                reference_members,
            )
        } else {
            None
        };
        let ruled_surface_operation = if kind == scope::DesignFeatureKind::SurfaceRuled {
            exact_ruled_surface_operation(
                bytes,
                start,
                paired_at,
                *reference_count_at,
                reference_members,
            )
        } else {
            None
        };
        let family = design_feature_family(&kind);
        let mut extrude_loss = None;
        let extrude_prologue = if family == Some(DesignFeatureFamily::Extrude) {
            let read = if typed_references {
                exact_typed_extrude_prologue(bytes, start, *reference_count_at, reference_members)
            } else {
                let stored_name_bytes = kind_end.checked_sub(kind_at.checked_add(4)?)?;
                let canonical_name_bytes = kind.as_str().encode_utf16().count().checked_mul(2)?;
                let canonical_frame_length = paired_at
                    .checked_sub(start)?
                    .checked_sub(stored_name_bytes)?
                    .checked_add(canonical_name_bytes)?;
                exact_extrude_prologue_with_canonical_length(
                    bytes,
                    start,
                    canonical_frame_length,
                    class_tag.as_str(),
                    paired_class_tag,
                    *reference_count_at,
                    reference_members,
                )
            };
            read.map_err(|refusal| extrude_loss = Some(refusal.loss()))
                .ok()
        } else {
            None
        };
        let extrude_walls = extrude_prologue
            .as_ref()
            .filter(|prologue| stores_wall_block(prologue, typed_references, None))
            .and_then(|prologue| {
                exact_extrude_walls(bytes, prologue, *reference_count_at, reference_members)
            });
        let extrude_side_controls = extrude_prologue.and_then(|prologue| {
            exact_extrude_side_controls(bytes, prologue, typed_references, reference_members)
        });
        let extrude_target_words = extrude_prologue.and_then(|prologue| {
            exact_extrude_target_words(bytes, prologue, typed_references, reference_members)
        });
        let coil_discriminators = if family == Some(DesignFeatureFamily::Coil) {
            exact_coil_discriminators(bytes, start, paired_at, &kind, reference_members)
        } else {
            None
        };
        let coil_transform = if family == Some(DesignFeatureFamily::Coil) {
            exact_scope_coil_transform(bytes, start, paired_at, &kind, reference_members)
        } else {
            None
        };
        let coil = if family == Some(DesignFeatureFamily::Coil) {
            Some(coil::DesignCoilScope {
                operation: coil_discriminators.as_ref().map(|fields| {
                    cadmpeg_f3d_native::records::identity::RecordedValue {
                        value: fields.operation,
                        offset: fields.operation_offset,
                    }
                }),
                extent: coil_discriminators
                    .as_ref()
                    .and_then(|fields| fields.extent),
                section: coil_discriminators.as_ref().and_then(|fields| {
                    let value = fields.section?;
                    Some(match fields.section_offset {
                        Some(offset) => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Located(
                                cadmpeg_f3d_native::records::identity::RecordedValue {
                                    value,
                                    offset,
                                },
                            )
                        }
                        None => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Unlocated(
                                value,
                            )
                        }
                    })
                }),
                section_placement: coil_discriminators.as_ref().and_then(|fields| {
                    let value = fields.section_placement?;
                    Some(match fields.section_placement_offset {
                        Some(offset) => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Located(
                                cadmpeg_f3d_native::records::identity::RecordedValue {
                                    value,
                                    offset,
                                },
                            )
                        }
                        None => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Unlocated(
                                value,
                            )
                        }
                    })
                }),
                clockwise: coil_discriminators.as_ref().map(|fields| {
                    match fields.clockwise_offset {
                        Some(offset) => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Located(
                                cadmpeg_f3d_native::records::identity::RecordedValue {
                                    value: fields.clockwise,
                                    offset,
                                },
                            )
                        }
                        None => {
                            cadmpeg_f3d_native::records::identity::MaybeRecordedValue::Unlocated(
                                fields.clockwise,
                            )
                        }
                    }
                }),
                placement: None,
                transform: coil_transform,
            })
        } else {
            None
        };

        let mut located_references = Vec::new();
        located_references.extend(
            reference_members
                .iter()
                .copied()
                .zip(reference_member_offsets.iter().copied())
                .map(
                    |(value, offset)| cadmpeg_f3d_native::records::identity::Located {
                        value,
                        offset,
                    },
                ),
        );
        let mut scope = DesignParameterScope::try_new(scope::DesignParameterScopeDraft {
            id: String::new(),
            byte_offset,
            class_tag: class_tag.clone(),
            record_index,
            frame_length: u64::try_from(paired_at.checked_sub(start)?).ok()?,
            kind_offset: u64::try_from(kind_at.checked_add(4)?).ok()?,
            feature_ordinal,
            feature_ordinal_offset: u64::try_from(kind_end).ok()?,
            label,
            history_state_id,

            previous_history_state_id,
            previous_history_state_id_offset: previous_history_state_id_offset
                .and_then(|offset| u64::try_from(offset).ok())
                .filter(|&offset| offset != 0),
            reference_count_offset: u64::try_from(*reference_count_at).ok()?,
            reference_members: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                located_references,
            ),
            payload: match kind {
                scope::DesignFeatureKind::SurfaceStitch => {
                    scope::DesignScopePayload::SurfaceStitch(surface_stitch_operation)
                }
                scope::DesignFeatureKind::SurfaceRuled => {
                    scope::DesignScopePayload::SurfaceRuled(ruled_surface_operation)
                }
                scope::DesignFeatureKind::Combine => scope::DesignScopePayload::Combine(
                    cadmpeg_f3d_native::records::feature::combine::DesignCombineScope {
                        operation: None,
                        named_tail: named_references,
                    },
                ),
                scope::DesignFeatureKind::BoundaryFill => scope::DesignScopePayload::BoundaryFill(
                    cadmpeg_f3d_native::records::feature::boundary_fill::DesignBoundaryFillScope {
                        prefix: None,
                        named_tail: named_references.filter(|_| registered_boundary_fill),
                    },
                ),
                kind => kind.try_into().ok()?,
            },
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: crate::design::decode::text::class_tag_from_view(paired_class_tag)
                .ok()?,
            paired_byte_offset: u64_from_index(paired_at),
        })
        .ok()?;
        scope.source_kind = source_kind;
        scope.tail_flags = tail_flags;
        if let Some(companion) = thread_companion {
            scope.companion_suppressed = Some(cadmpeg_f3d_native::records::identity::Located {
                value: companion.suppressed,
                offset: u64_from_index(kind_end.checked_add(companion.flag)?),
            });
        } else if reciprocal_hole_history.is_some() {
            let [(first_at, first), (second_at, second)] = reciprocal_hole_flags(bytes, &scope)?;
            let threaded = scope.reciprocal_hole_member_count() == Some(2);
            scope.companion_suppressed = Some(cadmpeg_f3d_native::records::identity::Located {
                value: first == 1 || (!threaded && second == 1),
                offset: if !threaded && first == 0 && second == 1 {
                    second_at
                } else {
                    first_at
                },
            });
        }
        if matches!(
            scope.kind(),
            scope::DesignFeatureKind::Face | scope::DesignFeatureKind::BaseFlange
        ) {
            scope.flange_side = flange_side(bytes, start, paired_at);
        }
        if let Some(prologue) = extrude_prologue {
            {
                let construction = Some(scope::DesignExtrudeScope {
                    extrude_prologue: Some(prologue),
                    extrude_side_controls,
                    extrude_target_words,
                    extrude_walls,
                    ..scope::DesignExtrudeScope::default()
                });
                if let scope::DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() {
                    *slot = construction;
                }
            }
        }
        if let Some(coil) = coil {
            {
                let construction = Some(coil);
                if let scope::DesignScopePayloadMut::SpirePrimitive(slot)
                | scope::DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut()
                {
                    *slot = construction;
                }
            }
        }
        if !surface_patch_boundaries.is_empty() {
            {
                let construction = surface_patch_boundaries;
                if let scope::DesignScopePayloadMut::SurfacePatch(slot) = scope.payload_mut() {
                    slot.boundaries = construction;
                }
            }
        }
        if let Some(operation) = base_flange_operation {
            {
                let construction = Some(scope::DesignBaseFlangeScope {
                    base_flange_operation: Some(operation),
                    ..scope::DesignBaseFlangeScope::default()
                });
                if let scope::DesignScopePayloadMut::BaseFlange(slot) = scope.payload_mut() {
                    *slot = construction;
                }
            }
        }
        if let Some(operation) = reverse_normal_operation {
            if let scope::DesignScopePayloadMut::ReverseNormal(slot) = scope.payload_mut() {
                *slot = Some(operation);
            }
        }
        if let Some(operation) = edge_flange_operation {
            {
                let construction = Some(operation);
                if let scope::DesignScopePayloadMut::EdgeFlange(slot) = scope.payload_mut() {
                    *slot = construction.into();
                }
            }
        }
        Some(Ok(ParsedScope {
            scope,
            extrude_loss,
        }))
    })()
    .transpose()
}

fn reciprocal_hole_tail(tail: &[u8], hole: u32) -> Option<usize> {
    if View::u32_le_at(tail, hole_tail::FEATURE_ORDINAL)? == 0
        || tail.get(hole_tail::ZERO_PREFIX..hole_tail::MEMBER_COUNT)? != [0; 8]
    {
        return None;
    }
    reciprocal_hole_members(tail, hole, hole_tail::MEMBER_COUNT, 1)
}

fn named_reciprocal_hole_history(tail: &[u8], hole: u32) -> Option<usize> {
    if View::u32_le_at(tail, hole_tail::FEATURE_ORDINAL)? == 0
        || tail.get(named_tail::ZERO_WORD..named_tail::LABEL_LENGTH)? != [0; 4]
    {
        return None;
    }
    let (label, count_at) = lp_utf16_bounded(tail, named_tail::LABEL_LENGTH, 1..=256)?;
    if label.chars().any(char::is_control) || View::u32_le_at(tail, count_at)? != 2 {
        return None;
    }
    reciprocal_hole_members(tail, hole, count_at, 2)
}

fn reciprocal_hole_members(
    tail: &[u8],
    hole: u32,
    count_at: usize,
    suppression_padding: usize,
) -> Option<usize> {
    const REFERENCE: usize = 11;
    const FLAG_RUN: usize = 3;
    const HISTORY_RUN: usize = 20;
    let reference = |at| super::shared_frames::marked_record_reference(tail, at);
    let flag = |at| tail.get(at).is_some_and(|byte| *byte <= 1);
    let self_at =
        count_at.checked_add(const { hole_tail::SELF_REFERENCE - hole_tail::MEMBER_COUNT })?;
    let thread = match View::u32_le_at(tail, count_at)? {
        1 => None,
        2 => Some(
            reference(self_at.checked_add(REFERENCE)?)
                .filter(|thread| *thread > 3 && *thread != hole)?,
        ),
        _ => return None,
    };
    let member_slots = 1_usize.checked_add(usize::from(thread.is_some()))?;
    let members_end = self_at.checked_add(REFERENCE.checked_mul(member_slots)?)?;
    if reference(self_at)? != hole
        || tail.get(members_end) != Some(&0)
        || !flag(members_end.checked_add(1)?)
        || tail.get(members_end.checked_add(2)?) != Some(&0)
    {
        return None;
    }
    let first_at = members_end.checked_add(FLAG_RUN)?;
    let first = reference(first_at)?;
    if thread.is_some_and(|thread| thread.checked_sub(1) != Some(first)) {
        return None;
    }
    let after_first = first_at.checked_add(REFERENCE)?;
    let history_at = match tail.get(after_first)? {
        0 => after_first.checked_add(1)?,
        _ => {
            reference(after_first)?;
            after_first.checked_add(REFERENCE)?
        }
    };
    let duration = View::f64_le_at(tail, history_at.checked_add(8)?)?;
    let second_at = history_at.checked_add(HISTORY_RUN)?;
    let marker_at = second_at.checked_add(REFERENCE)?;
    let marker_len_ok = marker_at
        .checked_add(marked_tail_end::LEN)
        .is_some_and(|expected| tail.len() == expected);
    let marker_byte_ok = marker_at
        .checked_add(marked_tail_end::MARKER)
        .and_then(|at| tail.get(at))
        == Some(&marked_tail_end::MARKER_VALUE);
    let marker = usize::from(
        suppression_padding == 1 && thread.is_some() && marker_len_ok && marker_byte_ok,
    );
    let flag_at =
        marker_at.checked_add(marker.checked_mul(marked_tail_end::SECOND_SUPPRESSION_FLAG)?)?;
    let flag_end = flag_at.checked_add(1)?;
    let third_at = flag_end.checked_add(suppression_padding)?;
    let closing_at = third_at.checked_add(REFERENCE)?;
    let closing_end = closing_at.checked_add(REFERENCE)?;
    (duration.is_finite()
        && duration >= 0.0
        && reference(second_at)? == first.checked_sub(1)?
        && flag(flag_at)
        && zeros_in(tail, flag_end..third_at)
        && reference(third_at)? == first.checked_sub(2)?
        && reference(closing_at)? == hole
        && tail.get(closing_end) == Some(&0)
        && tail.len() == closing_end.checked_add(1)?)
    .then_some(history_at)
}

fn reciprocal_hole_flags(bytes: &[u8], scope: &DesignParameterScope) -> Option<[(u64, u8); 2]> {
    let [first_at, second_at] = scope.reciprocal_hole_suppression_offsets()?;
    let flag = |offset| Some((offset, *bytes.get(usize::try_from(offset).ok()?)?));
    Some([flag(first_at)?, flag(second_at)?])
}

fn reciprocal_hole_suppression_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let [(first_at, first), (second_at, second)] = reciprocal_hole_flags(bytes, scope)?;
    let threaded = scope.reciprocal_hole_member_count() == Some(2);
    (if threaded { first == 1 && second == 0 } else { first != second }).then(|| {
        let thread = if threaded {
            " The Thread member keeps its own suppression state."
        } else {
            ""
        };
        crate::loss::F3dLossCode::FeatureHoleSuppressionConflict.note(format!(
            "Hole scope {} stores suppression flags {first} at byte {first_at} and {second} at byte {second_at}. Read the Hole as suppressed.{thread}",
            scope.id,
        ))
    })
}

fn bind_reciprocal_hole_thread_suppression(
    bytes: &[u8],
    scopes: &mut [DesignParameterScope],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let members = scopes
        .iter()
        .filter(|scope| scope.companion_suppressed.is_some())
        .filter_map(|hole| {
            let reference_at =
                usize::try_from(hole.reciprocal_hole_thread_reference_offset()?).ok()?;
            let thread = super::shared_frames::marked_record_reference(bytes, reference_at)?;
            let [_, (flag_at, flag)] = reciprocal_hole_flags(bytes, hole)?;
            Some((
                hole.id.clone(),
                thread,
                flag_at,
                flag == 1,
                (hole.record_index, hole.reciprocal_hole_marked(), flag == 1),
            ))
        })
        .collect::<Vec<_>>();
    let mut forms = std::collections::HashMap::<u32, Option<(u32, bool, bool)>>::new();
    for (_, thread, _, _, form) in &members {
        cadmpeg_core::collections::insert_consistent(&mut forms, *thread, *form);
    }
    for (hole, thread, flag_at, suppressed, _) in members {
        let mut bound = false;
        for scope in scopes.iter_mut().filter(|scope| {
            scope.kind() == scope::DesignFeatureKind::Thread && scope.record_index == thread
        }) {
            bound = true;
            if let Some(Some((named, true, false))) = forms.get(&thread) {
                if ambiguous_thread_flag_hole(bytes, scope) == Some(*named) {
                    let first_at = scope
                        .feature_ordinal_offset()
                        .checked_add(u64_from_index(
                            crate::layout::thread_hole_companion_tail::FLAGS,
                        ))
                        .ok_or_else(|| {
                            CodecError::malformed("Thread companion flag offset overflow")
                        })?;
                    let marked_at = scope
                        .feature_ordinal_offset()
                        .checked_add(u64_from_index(super::thread::MARKED_ACTIVE_FLAG))
                        .ok_or_else(|| {
                            CodecError::malformed("Thread marked active flag offset overflow")
                        })?;
                    scope.companion_suppressed =
                        Some(cadmpeg_f3d_native::records::identity::Located {
                            value: false,
                            offset: marked_at,
                        });
                    losses.push(crate::loss::F3dLossCode::FeatureThreadFlagMarkedFormAssumed.note(format!(
                        "Thread scope {} stores flag bytes 01 00 00 at byte {first_at} and names Hole record {named}, and the marked reciprocal tail of Hole scope {hole} names the Thread and stores Thread flag 0 at byte {flag_at}. Read the Thread as active by its marked-form flag at byte {marked_at}.",
                        scope.id,
                    )));
                }
            }
            match scope.stored_suppression() {
                None => {
                    scope.companion_suppressed = Some(cadmpeg_f3d_native::records::identity::Located {
                        value: suppressed,
                        offset: flag_at,
                    });
                }
                Some(own) if own != suppressed => losses.push(
                    crate::loss::F3dLossCode::FeatureThreadSuppressionConflict.note(format!(
                        "Thread scope {} stores suppression {} and Hole scope {hole} stores Thread suppression flag {} at byte {flag_at}. Read the Thread by its own state.",
                        scope.id,
                        u8::from(own),
                        u8::from(suppressed),
                    )),
                ),
                Some(_) => {}
            }
        }
        if !bound {
            losses.push(crate::loss::F3dLossCode::FeatureThreadSuppressionUnbound.note(format!(
                "Hole scope {hole} stores Thread suppression flag {} at byte {flag_at} for record {thread}, which has no decoded Thread scope.",
                u8::from(suppressed),
            )));
        }
    }
    for scope in scopes.iter() {
        let Some(named) = ambiguous_thread_flag_hole(bytes, scope) else {
            continue;
        };
        let flag_at = scope
            .feature_ordinal_offset()
            .checked_add(u64_from_index(
                crate::layout::thread_hole_companion_tail::FLAGS,
            ))
            .ok_or_else(|| CodecError::malformed("Thread companion flag offset overflow"))?;
        let tails = match forms.get(&scope.record_index) {
            None => "no reciprocal Hole tail names the Thread".to_owned(),
            Some(None) => "the reciprocal Hole tails that name the Thread differ".to_owned(),
            Some(Some((hole, marked, suppressed))) => format!(
                "the reciprocal Hole tails that name the Thread belong to Hole record {hole}, are {}, and store Thread flag {}",
                if *marked { "marked" } else { "unmarked" },
                u8::from(*suppressed),
            ),
        };
        losses.push(crate::loss::F3dLossCode::FeatureThreadFlagFormAssumed.note(format!(
            "Thread scope {} stores flag bytes 01 00 00 at byte {flag_at} and names Hole record {named}, and {tails}. Read the Thread as suppressed by its first-form flag.",
            scope.id,
        )));
    }
    Ok(())
}

/// The Hole that a Thread scope's companion tail names when the tail stores
/// `01 00 00` and the scope keeps the first-form flag.
fn ambiguous_thread_flag_hole(bytes: &[u8], scope: &DesignParameterScope) -> Option<u32> {
    let start = usize::try_from(scope.feature_ordinal_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let first_form =
        u64_from_index(start.checked_add(crate::layout::thread_hole_companion_tail::FLAGS)?);
    (scope.kind() == scope::DesignFeatureKind::Thread
        && scope.companion_suppressed.as_ref().map(|flag| flag.offset) == Some(first_form))
    .then(|| super::thread::ambiguous_companion_hole(bytes.get(start..end)?))
    .flatten()
}

fn exact_typed_canvas_scope_tail(tail: &[u8]) -> bool {
    tail.len() == typed_canvas_tail::LEN
        && View::u32_le_at(tail, typed_canvas_tail::FEATURE_ORDINAL)
            .is_some_and(|ordinal| ordinal != 0)
        && tail.get(typed_canvas_tail::ZERO_PREFIX..typed_canvas_tail::FIRST_COMPANION)
            == Some(&[0; 15])
        && typed_canvas_reference(
            tail,
            typed_canvas_tail::FIRST_COMPANION,
            crate::design::registrations::TRACKED_RESULTS_TABLE.guid,
        )
        .is_some_and(|index| index != 0)
        && View::u32_le_at(tail, typed_canvas_tail::HISTORY_STATE) == Some(u32::MAX)
        && View::f64_le_at(tail, typed_canvas_tail::DURATION)
            .is_some_and(|duration| duration.is_finite() && duration >= 0.0)
        && View::u32_le_at(tail, typed_canvas_tail::EPOCH)
            == View::u32_le_at(tail, typed_canvas_tail::REPEATED_EPOCH)
        && typed_canvas_reference(
            tail,
            typed_canvas_tail::SECOND_COMPANION,
            "5FBE538E-139B-46D4-BCAF-CC796D1E1F78",
        )
        .is_some_and(|index| index != 0)
        && tail.get(typed_canvas_tail::ZERO_BEFORE_THIRD..typed_canvas_tail::THIRD_COMPANION)
            == Some(&[0; 2])
        && typed_canvas_reference(
            tail,
            typed_canvas_tail::THIRD_COMPANION,
            "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
        )
        .is_some_and(|index| index != 0)
        && tail.get(typed_canvas_tail::ZERO_TAIL..) == Some(&[0; 2])
}

/// The reference table of a typed Canvas scope: none, or one of each of two types.
fn typed_canvas_references(bytes: &[u8], count_at: usize) -> Option<Vec<Located<u32>>> {
    const TYPES: [&str; 2] = [
        "5A1BF548-241F-46FD-9FB5-E4B05126EB9D",
        "7B6C3C2D-4096-4E6D-B225-699E8C2D9355",
    ];
    let types = match View::u32_le_at(bytes, count_at)? {
        0 => &TYPES[..0],
        2 => &TYPES[..],
        _ => return None,
    };
    let first = count_at.checked_add(4)?;
    types
        .iter()
        .enumerate()
        .map(|(ordinal, guid)| {
            let marker = first.checked_add(ordinal.checked_mul(local_reference_len(true))?)?;
            Some(Located {
                value: typed_canvas_reference(bytes, marker, guid)?,
                offset: u64_from_index(marker.checked_add(1)?),
            })
        })
        .collect()
}

fn exact_canvas_scope_tail(tail: &[u8], record_index: u32) -> bool {
    if tail.len() != canvas_tail::LEN {
        return false;
    }
    let reference = |at| super::shared_frames::marked_record_reference(tail, at);
    View::u32_le_at(tail, canvas_tail::FEATURE_ORDINAL).is_some_and(|ordinal| ordinal != 0)
        && tail.get(canvas_tail::ZERO_PREFIX..canvas_tail::MEMBER_COUNT) == Some(&[0; 8])
        && View::u32_le_at(tail, canvas_tail::MEMBER_COUNT) == Some(canvas_tail::MEMBER_COUNT_VALUE)
        && reference(canvas_tail::SELF_REFERENCE) == Some(record_index)
        && tail.get(canvas_tail::ZERO_BEFORE_COMPANION..canvas_tail::FIRST_COMPANION)
            == Some(&[0; 3])
        && reference(canvas_tail::FIRST_COMPANION).is_some_and(|index| index != 0)
        && tail.get(canvas_tail::ZERO_BEFORE_HISTORY)
            == Some(&canvas_tail::ZERO_BEFORE_HISTORY_VALUE)
        && View::u32_le_at(tail, canvas_tail::HISTORY_STATE)
            == Some(canvas_tail::HISTORY_STATE_VALUE)
        && View::f64_le_at(tail, canvas_tail::DURATION)
            .is_some_and(|value| value.is_finite() && value >= 0.0)
        && View::u32_le_at(tail, canvas_tail::EPOCH)
            == View::u32_le_at(tail, canvas_tail::REPEATED_EPOCH)
        && reference(canvas_tail::SECOND_COMPANION).is_some_and(|index| index != 0)
        && tail.get(canvas_tail::ZERO_BEFORE_THIRD..canvas_tail::THIRD_COMPANION) == Some(&[0; 2])
        && reference(canvas_tail::THIRD_COMPANION).is_some_and(|index| index != 0)
        && reference(canvas_tail::CLOSING_SELF_REFERENCE) == Some(record_index)
        && tail.get(canvas_tail::ZERO_TAIL) == Some(&canvas_tail::ZERO_TAIL_VALUE)
}

/// A same-segment reference that states no type inline.
fn plain_reference(
    bytes: &[u8],
    cursor: &mut usize,
) -> Option<cadmpeg_f3d_native::records::identity::Located<u32>> {
    let start = *cursor;
    let reference = item_tail::reference(bytes, cursor)?;
    (reference.inline_type.is_none() && cursor.checked_sub(start) == Some(11))
        .then_some(reference.record)
}

pub(in crate::design::decode) fn tail_label(
    bytes: &[u8],
    kind_end: usize,
) -> Option<(String, usize)> {
    if View::u32_le_at(bytes, kind_end)? == 0
        || bytes.get(
            kind_end.checked_add(named_tail::ZERO_WORD)?
                ..kind_end.checked_add(named_tail::LABEL_LENGTH)?,
        )? != [0; 4]
    {
        return None;
    }
    let (label, end) = lp_utf16_bounded(
        bytes,
        kind_end.checked_add(named_tail::LABEL_LENGTH)?,
        1..=256,
    )?;
    (!label.chars().any(char::is_control)).then_some((label, end.checked_sub(kind_end)?))
}

struct PlainScopeTail {
    references: scope::DesignNamedScopeReferences,
    previous_history_state_id: usize,
    state: TailStateAt,
}

fn plain_scope_tail(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    assemble: Option<u32>,
) -> Option<PlainScopeTail> {
    let bytes = bytes.get(..paired_at)?;
    let labeled = View::u32_le_at(bytes, kind_end.checked_add(named_tail::LABEL_LENGTH)?)? != 0;
    let (associated, mut cursor) = located_references_at(
        bytes,
        item_tail::associated_count_at(bytes, kind_end)?,
        false,
    )?;
    if associated.iter().any(|reference| reference.value == 0) {
        return None;
    }
    let state_at = cursor;
    cursor = cursor.checked_add(const { named_tail::FIRST_REFERENCE - named_tail::STATE_BYTES })?;
    let state = bytes.get(state_at..cursor)?;
    plain_reference(bytes, &mut cursor)?;
    // The form with byte `1` before the flags stores a slot. The form without
    // it has no associated and no closing reference, except in the short
    // closing form of an `Assemble` scope. A labeled tail and that form can
    // store a reference in the slot or omit the slot. An unlabeled tail with
    // either is a fixed tail.
    let state_offset = state_at.checked_sub(kind_end)?;
    let mut found = None;
    for form in ItemClosingForm::all() {
        let slotless = form.slot == OptionalTailReference::Absent;
        if (form.marked && slotless) || (!form.second_epoch && !labeled) {
            continue;
        }
        let Some(tail) = form.read(bytes, cursor) else {
            continue;
        };
        let Ok(own) = tail.own(bytes) else {
            continue;
        };
        let references = [
            tail.middle,
            Some(tail.companion),
            Some(tail.timestamps),
            own,
        ];
        if references
            .into_iter()
            .flatten()
            .any(|reference| reference.inline_type.is_some())
        {
            continue;
        }
        let closing = own.map(|own| own.record);
        let assemble_closing = || {
            form.second_epoch
                && assemble.is_some_and(|scope| {
                    matches!(associated.as_slice(), [first, _] if first.value == scope)
                        && closing.is_some_and(|closing| closing.value == scope)
                })
        };
        let bare = associated.is_empty()
            && closing.is_none()
            && (labeled || form.slot == OptionalTailReference::Null);
        if !(form.marked || bare || assemble_closing())
            || (bytes.get(tail.flags) == Some(&0) && *state != [0; 3])
            || bytes.get(tail.flags).is_none()
        {
            continue;
        }
        let next = PlainScopeTail {
            references: scope::DesignNamedScopeReferences {
                associated: associated.clone(),
                middle: tail.middle.map(|middle| middle.record),
                closing,
            },
            previous_history_state_id: tail.preceding.checked_sub(kind_end)?,
            state: TailStateAt {
                state: state_offset,
                flags: tail.flags.checked_sub(kind_end)?,
            },
        };
        if found.replace(next).is_some() {
            return None;
        }
    }
    found
}

pub(super) fn end_anchored_scope_tail(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    mirror_operands: bool,
) -> Option<TailStateAt> {
    use crate::layout::end_anchored_scope_tail_suffix as suffix;
    const MARKED_REFERENCE_LEN: usize = 13;
    let bytes = bytes.get(..paired_at)?;
    let tail = bytes.get(kind_end..)?;
    if let Some(references) = tail
        .len()
        .checked_sub(const { 2 * MARKED_REFERENCE_LEN })
        .and_then(|at| tail.get(at..))
    {
        if mirror_operands
            && references.len() == const { 2 * MARKED_REFERENCE_LEN }
            && references
                .chunks_exact(MARKED_REFERENCE_LEN)
                .all(|reference| {
                    super::shared_frames::marked_record_reference(reference, 0).is_some()
                        && reference.get(11..) == Some(&[0, 0][..])
                })
        {
            return None;
        }
    }
    let no_result_at = paired_at.checked_sub(suffix::LEN)?;
    let state_at = kind_end.checked_add(named_tail::STATE_BYTES)?;
    let state = bytes.get(state_at..state_at.checked_add(3)?)?;
    if no_result_at < state_at.checked_add(3)?
        || View::u32_le_at(bytes, kind_end)? == 0
        || View::u32_le_at(bytes, kind_end.checked_add(named_tail::ZERO_WORD)?)? != 0
        || View::u32_le_at(bytes, kind_end.checked_add(named_tail::ASSOCIATED_COUNT)?)? != 0
        || View::u32_le_at(bytes, kind_end.checked_add(named_tail::LABEL_LENGTH)?)? != 0
    {
        return None;
    }
    let flag = |at: usize| bytes.get(at).is_some_and(|flag| *flag <= 1);
    let mut cursor = no_result_at.checked_add(suffix::TIMESTAMP_REFERENCE)?;
    plain_reference(bytes, &mut cursor)?;
    let flags = no_result_at.checked_sub(kind_end)?;
    (flag(no_result_at)
        && flag(no_result_at.checked_add(suffix::ROLLED_BACK)?)
        && bytes.get(cursor..)? == [0; 2]
        && (bytes.get(no_result_at) == Some(&1) || state == [0; 3]))
        .then_some(TailStateAt {
            state: named_tail::STATE_BYTES,
            flags,
        })
}

pub(in crate::design) fn scope_feature_kind(
    stored: &str,
    type_family: Option<&scope::DesignFeatureKind>,
) -> Option<scope::DesignFeatureKind> {
    let literal = scope::DesignFeatureKind::try_from(stored.to_owned()).ok()?;
    Some(match (literal, type_family) {
        (_, Some(family)) => family.clone(),
        (literal, None) if literal.is_selected_by_type() => {
            scope::DesignFeatureKind::native(stored)
        }
        (literal, None) => literal,
    })
}

pub(crate) fn parameter_scope_payload_length(scope: &DesignParameterScope) -> Option<u64> {
    let kind_bytes = u64::try_from(scope.source_kind_name().encode_utf16().count())
        .ok()?
        .checked_mul(2)?;
    scope
        .frame_length()
        .checked_sub(kind_bytes)?
        .checked_sub(parameter_scope_label_bytes(scope)?)
}

pub(super) fn parameter_scope_label_bytes(scope: &DesignParameterScope) -> Option<u64> {
    let units = scope
        .label
        .as_ref()
        .map_or(0, |label| label.value.encode_utf16().count());
    u64::try_from(units).ok()?.checked_mul(2)
}

fn extrude_extent_native_loss(
    scope: &DesignParameterScope,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude)
        && scope.extrude_prologue().is_none())
    .then(|| {
        crate::loss::F3dLossCode::FeatureExtrudeExtentNative.note(format!(
            "Extrude scope {} retains its unassigned extent payload and ordered references.",
            scope.id
        ))
    })
}

fn rectangular_construction_or_native(
    construction: Result<
        Option<
            cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternConstruction,
        >,
        CodecError,
    >,
    scope: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    Option<cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternConstruction>,
    CodecError,
> {
    match construction {
        Err(CodecError::Malformed(reason)) => {
            losses.push(crate::loss::F3dLossCode::FeatureRectangularPatternConstructionNative.note(format!(
                "scope {scope} retains its rectangular-pattern construction in its native record: {reason}"
            )));
            Ok(None)
        }
        result => result,
    }
}

#[cfg(test)]
mod tests;
