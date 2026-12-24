// SPDX-License-Identifier: Apache-2.0
//! Decode parameter scopes and parse one scope payload.

pub(crate) mod family;

pub(crate) fn scan_kind(guid: &str) -> Option<crate::records::feature::scope::DesignFeatureKind> {
    family::from_type_guid(guid)
}

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::decode::u64_from_index;

use super::assembly_alignment::exact_assembly_alignment_with_types;
use super::axial_assembly::bind_axial_assembly_operand_targets;
use super::axial_assembly::bind_joint_origin_frames_from_assemblies;
use super::axial_assembly::fill_identity_joint_origins;
use super::base_feature::{
    exact_base_feature_construction, timeline_body_owners, timeline_owned_base_feature,
    TimelineBodyOwner,
};
use super::chamfer_set::chamfer_set_list;
use super::coil::bind_coil_extent_from_parameters;
use super::coil::exact_coil_discriminators;
use super::coil::exact_coil_placement;
use super::coil::exact_long_coil_transform;
use super::combine::{exact_combine_operation, MiddleLists};
use super::component_constructions::bind_component_pattern_occurrences;
use super::component_constructions::component_insert_construction;
use super::component_constructions::exact_copy_paste_component_operation;
use super::copy_paste_bodies::exact_copy_paste_bodies_operation;
use super::derived_instance;
use super::direct_face::exact_axis_owner_scale;
use super::direct_face::exact_direct_face_operation;
use super::direct_face::exact_modify_operation;
use super::direct_face::exact_move_face_operation;
use super::direct_face::exact_move_operation;
use super::direct_face::exact_scale_operation;
use super::direct_face::marked_move_transform_loss;
use super::direct_face::move_transform_prefix_losses;
use super::direct_face::move_transform_references_loss;
use super::draft::exact_draft_operation_with_owners;
use super::emboss::exact_emboss_construction;
use super::extrude::place_words::exact_extrude_target_words;
use super::extrude::side_controls::exact_extrude_side_controls;
use super::extrude::walls::{exact_extrude_walls, stores_wall_block};
use super::extrude::{
    exact_extrude_prologue_with_canonical_length, exact_typed_extrude_prologue, ExtrudeScopeSpan,
};
use super::fillet_set::fillet_set_list;
use super::fixed_parameters::exact_fixed_chamfer_parameters;
use super::fixed_parameters::exact_fixed_extrude_parameters;
use super::fixed_parameters::exact_fixed_fillet_parameters;
use super::hole::exact_hole_construction;
use super::path_feature::{
    exact_path_feature_construction, loft_end_condition_loss, loft_lists_loss,
    loft_merge_flag_loss, marker_one_revolve_assumed_length, referenced_revolve_reference_loss,
    three_flag_loft_settings_loss,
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
use crate::bytes::lp_ascii_filtered_view;
use crate::container::ContainerScan;
use crate::design::decode::assembly::exact_legacy_as_built_421_operands;
use crate::design::decode::canvas::typed_canvas_reference;
use crate::design::decode::operands::construction_groups::RecordFrame;
use crate::design::decode::text::design_record_id;
use crate::design::design_feature_family;
use crate::design::DesignFeatureFamily;
use crate::ids;
use crate::ids::native_stream;
use crate::layout::canvas_scope_tail_98 as canvas_tail;
use crate::layout::canvas_scope_typed_tail as typed_canvas_tail;
use crate::layout::marked_reciprocal_hole_tail_end as marked_tail_end;
use crate::layout::named_parameter_scope_tail as named_tail;
use crate::layout::reciprocal_hole_tail as hole_tail;
use crate::layout::typed_reference_parameter_scope_tail as typed_tail;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::scope_layout::{
    fixed_tail_previous_history_offset, parameter_scope_tail_length_is_valid, sole,
    typed_scope_previous_history_offset, OptionalTailReference, OrdinaryRigidGroupTail,
    RigidGroupLayout,
};
use crate::records::feature::{assembly, coil, direct_face, scope, scope::DesignParameterScope};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use std::collections::{HashMap, HashSet};

/// Which prerequisites product depth needs from Design streams and `.smbh` headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PrereqMode {
    GeometryOnly,
    NonHistoryDesign,
    #[default]
    FullDesign,
}

/// Design records that parameter-scope decoding reads.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ParameterScopeSources<'a> {
    pub(crate) entities: &'a [crate::records::entity_header::DesignEntityHeader],
    pub(crate) types: &'a [crate::records::entity_header::SegmentType],
    pub(crate) parameters: &'a [crate::records::parameters::DesignParameter],
    pub(crate) parameter_owners: &'a [crate::records::parameters::DesignParameterOwner],
    pub(crate) component_occurrences:
        &'a [crate::records::feature::assembly_features::DesignComponentOccurrence],
    pub(crate) recipes: &'a [crate::records::recipes::ConstructionRecipe],
    pub(crate) sheet_metal_settings:
        &'a [crate::records::sheet_metal_settings::DesignSheetMetalSettings],
}

#[derive(Debug, Default)]
pub(crate) struct DecodedParameterScopes {
    pub(crate) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    pub(crate) scopes: Vec<DesignParameterScope>,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) work_plane_inferred_axes: HashMap<String, (u64, [u8; 2])>,
}

#[cfg(test)]
/// Decode every canonical sketch or construction-operation scope, including
/// scopes that own no parameters and therefore have no owner-frame backlink.
pub(crate) fn decode_parameter_scopes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
) -> Result<DecodedParameterScopes, CodecError> {
    decode_parameter_scopes_with_mode(ctx, scan, sources, PrereqMode::FullDesign)
}

/// Decode parameter scopes according to `mode`, parallelizing both across streams
/// and across candidate header chunks inside each stream.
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
    let mut done = 0;
    if entries.len() > 1 {
        let results = ctx.fork_each(cadmpeg_core::parallelism(), &entries, |ctx, entry| {
            read_streams(ctx, scan, sources, mode, std::slice::from_ref(entry)).ok()
        });
        for result in results {
            if !ctx.commit_fork(&result) {
                break;
            }
            let part = result.value;
            given_up.extend(part.given_up);
            out.extend(part.scopes);
            losses.extend(part.losses);
            work_plane_inferred_axes.extend(part.work_plane_inferred_axes);
            done += 1;
        }
    }
    if done < entries.len() {
        let part = read_streams(ctx, scan, sources, mode, &entries[done..])?;
        given_up.extend(part.given_up);
        out.extend(part.scopes);
        losses.extend(part.losses);
        work_plane_inferred_axes.extend(part.work_plane_inferred_axes);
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
    stream: &'a str,
    records: &'a IndexedRecordOffsets,
    stream_types: &'a HashMap<u64, (&'a str, u32)>,
    class_types: &'a HashMap<u32, &'a crate::records::entity_header::SegmentType>,
    operation_base: Option<u32>,
    axis_classes: &'a HashMap<u32, (&'a str, u32)>,
    body_owners: &'a HashMap<u32, Vec<TimelineBodyOwner>>,
    split_face_frames: &'a [crate::design::decode::meta::DesignPrimaryFrame<'a>],
    paste_nodes: &'a super::base_feature::PasteNodes,
    mesh_scope_ranges: &'a HashMap<u64, (usize, usize)>,
    placement_owners:
        &'a std::sync::OnceLock<Vec<crate::records::parameters::DesignParameterOwner>>,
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
    /// The frames of identity carriers by scope offset, for
    /// `fill_identity_joint_origins`.
    identity_joint_origins: HashMap<u64, scope::DesignJointOriginTransform>,
}

fn read_streams(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    sources: &ParameterScopeSources<'_>,
    mode: PrereqMode,
    entries: &[&cadmpeg_core::ContainerEntry],
) -> Result<DecodedParameterScopes, CodecError> {
    let ParameterScopeSources {
        types,
        parameter_owners,
        ..
    } = *sources;
    let mut given_up = Vec::new();
    let mut out = Vec::new();
    let mut losses = Vec::new();
    let mut work_plane_inferred_axes = HashMap::new();
    let full_history_payloads = mode == PrereqMode::FullDesign;
    for &entry in entries {
        let stream_scope_start = out.len();
        let stream_view = scan
            .entry_view(&entry.name)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {} not found", entry.name)))?;
        let bytes = stream_view.window();
        let stream = crate::ids::native_scope(&entry.name);
        let owner_targets = if mode == PrereqMode::NonHistoryDesign {
            parameter_owners
                .iter()
                .filter(|owner| native_stream(owner.id()) == Some(stream.as_str()))
                .map(crate::records::parameters::DesignParameterOwner::scope_record_index)
                .collect::<HashSet<_>>()
        } else {
            HashSet::new()
        };
        let records = IndexedRecordOffsets::build(bytes);
        let stream_types = crate::design::decode::meta::stream_types_by_entity(types, &entry.name);
        let class_types =
            crate::design::decode::meta::stream_types_by_class_tag(types, &entry.name);
        let axis_classes = class_types
            .iter()
            .map(|(code, row)| (*code, (row.type_guid.as_str(), row.version)))
            .collect::<HashMap<_, _>>();
        let body_owners = if full_history_payloads {
            timeline_body_owners(bytes, &records, class_types.values().copied())
        } else {
            HashMap::new()
        };
        let needs_browser_metadata = full_history_payloads
            && body_owners
                .values()
                .flatten()
                .any(TimelineBodyOwner::keeps_sources);
        let metadata = if full_history_payloads
            && (needs_browser_metadata
                || class_types.values().any(|row| {
                    row.type_guid.as_str().eq_ignore_ascii_case(
                        crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID,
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
            sources: paste_metadata
                .and_then(|metadata| {
                    crate::design::decode::presentation::scan_browser_node_suffixes(
                        scan,
                        &entry.name,
                        bytes,
                        metadata,
                    )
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
        };
        let mut direct_joint_origin_offsets = HashSet::new();
        let mut identity_joint_origins = HashMap::new();
        let mut mesh_scope_ranges = HashMap::new();
        if full_history_payloads
            && class_types.values().any(|info| {
                !info.entities.is_empty()
                    && crate::records::feature::mesh_face_groups::SCOPE_TYPES
                        .iter()
                        .any(|(guid, _, _)| info.type_guid.as_str().eq_ignore_ascii_case(guid))
            })
        {
            if let Some(meta) =
                crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
            {
                for frame in crate::metastream::primary_record_frames(&meta, bytes.len())? {
                    if stream_types
                        .get(&frame.entity_id)
                        .is_some_and(|(registered, _)| {
                            crate::records::feature::mesh_face_groups::SCOPE_TYPES
                                .iter()
                                .any(|(guid, _, _)| registered.eq_ignore_ascii_case(guid))
                        })
                        && frame.member_end < frame.end
                    {
                        mesh_scope_ranges.insert(frame.entity_id, (frame.start, frame.member_end));
                    }
                }
            }
        }
        let placement_owners = std::sync::OnceLock::new();
        let joint_claims = std::sync::OnceLock::new();
        let stream_ctx = StreamScopeContext {
            scan,
            entry_name: &entry.name,
            stream_view,
            bytes,
            stream: &stream,
            records: &records,
            stream_types: &stream_types,
            class_types: &class_types,
            operation_base: super::position::operation_base_version(&class_types),
            axis_classes: &axis_classes,
            body_owners: &body_owners,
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
        let mut done_chunks = 0usize;
        let workers = cadmpeg_core::parallelism();
        if workers > 1 && headers.len() >= 32 {
            let chunks = headers.chunks(32).collect::<Vec<_>>();
            let forks = ctx.fork_each(workers, &chunks, |local_ctx, chunk| {
                decode_header_chunk(local_ctx, &stream_ctx, chunk).ok()
            });
            for fork in forks {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                let mut chunk_out = fork.value;
                given_up.append(&mut chunk_out.given_up);
                out.append(&mut chunk_out.scopes);
                losses.append(&mut chunk_out.losses);
                work_plane_inferred_axes.extend(chunk_out.work_plane_inferred_axes);
                direct_joint_origin_offsets.extend(chunk_out.direct_joint_origin_offsets);
                identity_joint_origins.extend(chunk_out.identity_joint_origins);
                done_chunks += 1;
            }
        }
        for chunk in headers.chunks(32).skip(done_chunks) {
            let mut chunk_out = decode_header_chunk(ctx, &stream_ctx, chunk)?;
            given_up.append(&mut chunk_out.given_up);
            out.append(&mut chunk_out.scopes);
            losses.append(&mut chunk_out.losses);
            work_plane_inferred_axes.extend(chunk_out.work_plane_inferred_axes);
            direct_joint_origin_offsets.extend(chunk_out.direct_joint_origin_offsets);
            identity_joint_origins.extend(chunk_out.identity_joint_origins);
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
        bind_axial_assembly_operand_targets(bytes, &records, &mut out[stream_scope_start..])?;
        fill_identity_joint_origins(
            bytes,
            &mut out[stream_scope_start..],
            identity_joint_origins,
            &mut losses,
        );
        bind_reciprocal_hole_thread_suppression(bytes, &mut out[stream_scope_start..], &mut losses);
        if mode == PrereqMode::FullDesign {
            losses.extend(super::position::records_without_scope(
                headers
                    .iter()
                    .filter(|header| {
                        class_types
                            .get(&header.class_tag.code())
                            .is_some_and(|row| {
                                row.type_guid
                                    .as_str()
                                    .eq_ignore_ascii_case(super::position::TYPE_GUID)
                            })
                    })
                    .map(|header| header.record_index),
                &out[stream_scope_start..],
                &entry.name,
            ));
        }
    }
    Ok(DecodedParameterScopes {
        given_up,
        scopes: out,
        losses,
        work_plane_inferred_axes,
    })
}

fn decode_header_chunk(
    ctx: &DecodeContext<'_>,
    stream_ctx: &StreamScopeContext<'_>,
    headers: &[RecordFrame],
) -> Result<HeaderChunkOutput, CodecError> {
    use scope::DesignFeatureKind as Kind;
    let &ParameterScopeSources {
        entities,
        parameters,
        parameter_owners,
        component_occurrences,
        recipes,
        ..
    } = stream_ctx.sources;
    let scan = stream_ctx.scan;
    let stream_view = stream_ctx.stream_view;
    let bytes = stream_ctx.bytes;
    let stream = stream_ctx.stream;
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
        let Some(mut scope) = parse_registered_parameter_scope(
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
        losses.extend(super::assembly_v3::unverified_slot_reference(
            bytes,
            &scope,
            type_guid,
            stream_types,
        ));
        losses.extend(super::assembly_v3::assumed_tail_state(
            bytes,
            &scope,
            stream_types,
        ));
        // Alignment and component-pattern scopes prove their occurrence
        // paths with parameter-owner backlinks. Read those headers only
        // when the model has carriers that can use them.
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
        if scope.kind() == scope::DesignFeatureKind::Extrude && scope.extrude_prologue().is_none() {
            let start = usize::try_from(scope.byte_offset())
                .map_err(|_| CodecError::malformed("F3D Extrude scope offset"))?;
            let count_at = usize::try_from(scope.reference_count_offset())
                .map_err(|_| CodecError::malformed("F3D Extrude reference-count offset"))?;
            losses.push(super::extrude::extrude_prologue_loss(
                bytes,
                start,
                count_at,
                &scope
                    .reference_members()
                    .values()
                    .copied()
                    .collect::<Vec<_>>(),
            ));
        }
        if scope.companion_suppressed.is_some() {
            losses.extend(reciprocal_hole_suppression_loss(bytes, &scope));
        }
        let type_info = stream_types.get(&u64::from(scope.record_index)).copied();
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
        if let scope::DesignScopePayload::SurfaceRuled(operation) = scope.payload() {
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
        if type_info.is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(super::position::TYPE_GUID))
        {
            scope.captured_positions = super::position::decode(
                ctx,
                bytes,
                records,
                &scope,
                stream_types,
                stream_ctx.operation_base,
            )?
            .map(Box::new);
            losses.extend(match &scope.captured_positions {
                Some(positions) => super::position::assumptions(bytes, &scope, positions),
                None => Some(crate::loss::F3dLossCode::PositionEnvelopeUnparsed.note(format!(
                    "Position scope {} has no admitted captured-position envelope, or its rows, joints and paths exceed the retained budget; the decoder retains its native scope.", scope.id
                ))),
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
        super::split::decode_split_tool_extension(bytes, &mut scope, losses);
        bind_coil_extent_from_parameters(&mut scope, parameters, parameter_owners);
        let version = class_types
            .get(&scope.class_tag.code())
            .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(HEM_GUID))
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
                sketch_scope_entity(bytes, frame, scope.record_index, stream, entities, records)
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
                Some((frame, carrier)) if carrier.stores_identity_marker() => {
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
                    hole.construction
                });
                slot.extent = extent;
            }
        }
        if let Some(placement) = exact_coil_placement(ctx, bytes, records, &scope, recipes)? {
            if let scope::DesignScopePayloadMut::SpirePrimitive(slot)
            | scope::DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut()
            {
                slot.get_or_insert_with(Default::default).placement = Some(placement);
            }
        }
        if let Some(construction) =
            super::sphere::decode(bytes, records, &scope, parameter_owners, parameters)
                .map(crate::records::feature::primitives::DesignSolidPrimitive::Sphere)
                .or_else(|| {
                    exact_solid_primitive(bytes, records, &scope, parameter_owners, parameters)
                })
        {
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::SpherePrimitive(slot),
                    crate::records::feature::primitives::DesignSolidPrimitive::Sphere(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::TorusPrimitive(slot),
                    crate::records::feature::primitives::DesignSolidPrimitive::Torus(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::BoxPrimitive(slot),
                    crate::records::feature::primitives::DesignSolidPrimitive::Box(value),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::CylinderPrimitive(slot),
                    crate::records::feature::primitives::DesignSolidPrimitive::Cylinder(value),
                ) => *slot = Some(value),
                _ => {
                    return Err(CodecError::NotImplemented(
                        "F3D solid primitive payload kind mismatch".into(),
                    ));
                }
            }
        }
        {
            let construction = exact_direct_face_operation(bytes, records, &scope, losses);
            let scope_offset = scope.byte_offset();
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::OffsetFaces(slot),
                    Some(direct_face::DesignDirectFaceOperation::OffsetFaces(value)),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::Shell(slot),
                    Some(direct_face::DesignDirectFaceOperation::Shell(value)),
                ) => {
                    if !value.auxiliary_references.is_empty() {
                        losses.push(
                                crate::loss::F3dLossCode::FeatureShellAuxiliaryReferencesNative
                                    .note(format!(
                                        "Shell scope at {} in {} projects from its wall slot and face group; its auxiliary references {:?} have no neutral form.",
                                        scope_offset,
                                        stream_ctx.entry_name,
                                        value.auxiliary_references
                                    )),
                            );
                    }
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
        if let Some(operation) = exact_modify_operation(bytes, records, &scope) {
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
            let construction = exact_scale_operation(bytes, records, &scope, stream_types, losses)
                .or_else(|| {
                    exact_axis_owner_scale(
                        bytes,
                        records,
                        &scope,
                        stream_types,
                        parameters,
                        parameter_owners,
                    )
                });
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
            let sets = fillet_set_list(bytes, records, &scope, parameters, parameter_owners)
                .map(|(sets, notes)| {
                    if notes.run_flag_clear {
                        losses.push(crate::loss::F3dLossCode::FeatureFilletRunFlagUnread.note(format!(
                            "Fillet {} stores zero in the flag of its current flag run; the meaning of the flag is open (DR-390).",
                            scope.id
                        )));
                    }
                    if notes.padding_assumed {
                        losses.push(crate::loss::F3dLossCode::FeatureFilletPaddingAssumed.note(format!(
                            "Fillet {} stores nonzero bytes in the third byte of its compact flag run (DR-390) or in the padding of its current flag run or current set frames (DR-4212B); they are read as padding.",
                            scope.id
                        )));
                    }
                    sets
                });
            if let scope::DesignScopePayloadMut::Fillet(slot) = scope.payload_mut() {
                *slot = crate::records::feature::fillet_set::DesignFilletScope::admit(
                    construction,
                    sets,
                );
            }
        }
        {
            let construction =
                exact_fixed_chamfer_parameters(bytes, records, &scope, parameter_owners);
            let sets = chamfer_set_list(bytes, records, &scope);
            if let scope::DesignScopePayloadMut::Chamfer(slot) = scope.payload_mut() {
                *slot = crate::records::feature::chamfer_set::DesignChamferScope {
                    fixed: construction,
                    sets,
                };
            }
        }
        if let Some(construction) =
            exact_path_feature_construction(bytes, records, &scope, parameter_owners)
        {
            if let crate::records::feature::path_features::DesignPathFeatureConstruction::Loft(
                value,
            ) = &construction
            {
                losses.extend(three_flag_loft_settings_loss(bytes, &scope, value));
                losses.extend(loft_lists_loss(&scope, value));
                let type_version = class_types
                    .get(&scope.class_tag.code())
                    .map(|row| row.version);
                losses.extend(loft_merge_flag_loss(&scope, value, type_version));
                losses.extend(loft_end_condition_loss(&scope, value, type_version));
            }
            if let crate::records::feature::path_features::DesignPathFeatureConstruction::Revolve(
                value,
            ) = &construction
            {
                losses.extend(referenced_revolve_reference_loss(bytes, &scope, value));
            }
            match (scope.payload_mut(), construction) {
                (
                    scope::DesignScopePayloadMut::Revolve(slot),
                    crate::records::feature::path_features::DesignPathFeatureConstruction::Revolve(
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
                    crate::records::feature::path_features::DesignPathFeatureConstruction::Loft(
                        value,
                    ),
                ) => *slot = Some(value),
                (
                    scope::DesignScopePayloadMut::Sweep(slot),
                    crate::records::feature::path_features::DesignPathFeatureConstruction::Sweep(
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
            let middle_lists = MiddleLists::of(&scope, class_types);
            let construction = exact_combine_operation(
                bytes,
                records,
                &scope,
                (stream_types, middle_lists),
                losses,
            )?;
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
            let construction =
                exact_draft_operation_with_owners(bytes, records, &scope, parameter_owners);
            if let scope::DesignScopePayloadMut::Draft(slot) = scope.payload_mut() {
                *slot = construction;
            }
        }
        {
            let construction = exact_circular_pattern_construction_with_owners(
                bytes,
                records,
                &scope,
                parameter_owners,
            )?;
            if let Some(stored) = &construction {
                let linked = matches!(
                    stored.axis,
                    crate::records::feature::patterns::DesignCircularPatternAxis::Inline { .. }
                ) && records
                    .frames(stored.axis_record_index)
                    .any(|(start, end)| {
                        matches!(
                            end.checked_sub(start),
                            Some(
                                crate::layout::circular_pattern_linked_axis_record::LEN
                                    | crate::layout::rectangular_pattern_linked_extent_direction_record::LEN
                            )
                        )
                    });
                if linked {
                    losses.push(
                        crate::loss::F3dLossCode::FeatureCircularPatternAxisLinksNative.note(
                            format!(
                            "scope {} retains auxiliary axis selection links in its native bytes",
                            scope.id
                        ),
                        ),
                    );
                }
            }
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
                    stream_types,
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
            }
            if let scope::DesignScopePayloadMut::RPattern(slot)
            | scope::DesignScopePayloadMut::RectangularPattern(slot) = scope.payload_mut()
            {
                *slot = construction;
            }
        }
        {
            let mut construction = exact_assembly_alignment_with_types(
                ctx,
                bytes,
                records,
                &scope,
                parameter_owners,
                stream_types,
            )?;
            if let Some(alignment) = &mut construction {
                super::assembly_v3::separate_joint::bind(
                    &super::assembly_v3::separate_joint::Sources {
                        bytes,
                        records,
                        types: stream_types,
                        owners: parameter_owners,
                        occurrences: component_occurrences,
                    },
                    &scope,
                    alignment,
                    || {
                        stream_ctx.joint_claims.get_or_init(|| {
                            super::assembly_v3::separate_joint::joint_claims(
                                bytes,
                                records,
                                stream_types,
                            )
                        })
                    },
                )?;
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
        let legacy_form = scope
            .assembly_alignment()
            .and_then(|alignment| {
                let assembly::DesignAssemblyAlignmentForm::SolvedOnly {
                    solved_frame,
                    limits,
                } = alignment.form.as_ref()?
                else {
                    return None;
                };
                let carriers = match exact_legacy_as_built_421_operands(
                    ctx,
                    bytes,
                    records,
                    &scope,
                    stream_types,
                    recipes,
                    solved_frame,
                ) {
                    Ok((carriers, input_loss)) => {
                        losses.extend(input_loss);
                        carriers?
                    }
                    Err(error) => return Some(Err(error)),
                };
                Some(Ok(
                    assembly::DesignAssemblyAlignmentForm::LegacyAsBuilt421 {
                        carriers,
                        solved_frame: solved_frame.clone(),
                        limits: limits.clone(),
                        frames_field_present: true,
                    },
                ))
            })
            .transpose()?;
        if let (Some(alignment), Some(form)) = (scope.assembly_alignment_mut(), legacy_form) {
            alignment.form = Some(form);
        }
        {
            let construction = component_insert_construction(bytes, records, &scope, losses)?;
            let unresolved_placement = construction
                .is_none()
                .then(|| {
                    super::component_constructions::unresolved_component_insert_placement(
                        bytes, &scope,
                    )
                })
                .flatten()
                .map(|mut placement| {
                    placement.carrier_record_index =
                        super::component_constructions::unresolved_component_insert_carrier(
                            bytes, records, &scope,
                        );
                    placement
                });
            if let scope::DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
                slot.construction = construction;
                slot.unresolved_placement = unresolved_placement;
            }
        }
        {
            let construction =
                derived_instance::construction(ctx, bytes, records, &scope, component_occurrences)?;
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
        {
            let construction = exact_copy_paste_bodies_operation(bytes, records, &scope);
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
                None => exact_base_feature_construction(bytes, &scope)?,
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
    stream: &str,
    entities: &'a [crate::records::entity_header::DesignEntityHeader],
    records: &IndexedRecordOffsets,
) -> Option<(&'a crate::records::entity_header::DesignEntityHeader, usize)> {
    let first_at = first_marked_reference_offsets(frame);
    let candidates = entities
        .iter()
        .filter_map(|entity| {
            if native_stream(&entity.id) != Some(stream) || !entity.in_sketch_module() {
                return None;
            }
            let suffix = u32::try_from(entity.entity_id.suffix()).ok()?;
            Some((entity, *first_at.get(&suffix)?))
        })
        .collect::<Vec<_>>();
    if let [(entity, at)] = candidates.as_slice() {
        return Some((entity, at + 1));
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
            return Some((entity, at + 1));
        }
    }
    let mut plain = candidates.into_iter().filter_map(|(entity, _)| {
        let at = memchr::memchr_iter(1, frame).find(|at| {
            crate::bytes::local_reference_target(frame, *at, false).map(u64::from)
                == Some(entity.entity_id.suffix())
        })?;
        Some((entity, at))
    });
    match (plain.next(), plain.next()) {
        (Some((entity, at)), None) => Some((entity, at + 1)),
        _ => None,
    }
}

fn first_marked_reference_offsets(frame: &[u8]) -> HashMap<u32, usize> {
    let mut first_at = HashMap::new();
    for at in memchr::memchr_iter(1, frame) {
        if let Some(suffix) = crate::bytes::local_reference_target(frame, at, false)
            .or_else(|| crate::bytes::typed_local_reference_target(frame, at))
        {
            first_at.entry(suffix).or_insert(at);
        }
    }
    first_at
}

/// Byte offsets of the primary record frames that each Design stream's
/// `MetaStream` record index names, keyed by native stream scope.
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
        let scope = crate::ids::native_scope(&entry.name);
        for frame in crate::metastream::primary_record_frames(&meta, bytes.len())? {
            out.insert((scope.clone(), u64_from_index(frame.start)));
        }
    }
    Ok(out)
}

/// Whether any stream holds more than one candidate envelope for the same
/// parameter-scope record index.
pub(crate) fn has_duplicate_scope_keys(scopes: &[DesignParameterScope]) -> bool {
    let mut seen = HashSet::with_capacity(scopes.len());
    scopes.iter().any(|scope| {
        let stream = native_stream(&scope.id).unwrap_or(ids::DEFAULT_STREAM);
        !seen.insert((stream, scope.record_index))
    })
}

/// Admit one envelope for every logical scope identity.
///
/// Some Design streams retain more than one complete envelope for one record
/// index. An envelope is history-bound when it resolves to one ASM state pair
/// through the history header links. Binding output is not read, so selection
/// does not depend on whether history binding ran. Exactly one history-bound
/// envelope is authoritative. Several envelopes bound to one ASM state pair,
/// with no primary-indexed envelope, are selected as unbound envelopes.
/// Otherwise, with none history-bound, the later
/// envelope is authoritative when the envelopes are equivalent or differ only
/// in their tail state bytes or Thread companion suppression flags; else the
/// primary-indexed envelope; else the later envelope when the envelopes differ
/// only in their tail flags. Where that later envelope stores no flags and no
/// companion suppression flag, it takes the flags of the latest earlier
/// envelope that stores them before its own start. Groups are resolved in record order,
/// so their notes and the first unresolved group are the same on every decode.
/// An unresolved group remains an error. Position envelopes without ordered
/// references take no part in a group that has other envelopes, and an
/// unresolved group of them alone is not decoded.
pub(crate) fn admit_history_bound_scope_variants(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scopes: &mut Vec<DesignParameterScope>,
    histories: &[crate::history_records::AsmHistory],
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
                crate::history_records::states::header_scope_previous_history_state_id(
                    scope, histories,
                )
            else {
                continue;
            };
            if crate::history_records::states::unique_header_history_state_pair(
                histories,
                state_id,
                previous_state_id,
            )
            .is_some()
            {
                bound.push((*index, (state_id, previous_state_id)));
            }
        }
        // Without a history binding, the envelope that the stream's primary
        // record index names is the live one when it is unique in the group.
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
            // Envelopes bound to the same ASM transition are copies of one
            // record state, so the binding does not choose between them.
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
            // Several envelopes resolve to ASM transitions, so two copies of
            // one payload can be bound to different transitions.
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
                return Err(CodecError::Malformed(
                    "Design scope record identity has unresolved duplicate envelopes".into(),
                ));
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

/// The flags that the `keep` envelope of a group that differs only in its tail
/// state takes from the latest earlier envelope that stores them before the
/// start of `keep`, where `keep` stores none, and the loss note of the group.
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
    let spell = |flags: scope::DesignScopeTailFlags| {
        let [first, second, third] = flags.stored_state();
        format!(
            "state={first}{second}{third}, no-result={}, rolled-back={}",
            flags.no_result, flags.rolled_back
        )
    };
    let companion =
        |scope: &DesignParameterScope| scope.companion_suppressed.map(|flag| flag.value);
    let spell_scope = |scope: &DesignParameterScope| match (scope.tail_flags, companion(scope)) {
        (Some(flags), _) => spell(flags),
        (None, Some(suppressed)) => format!("companion suppression flag={}", u8::from(suppressed)),
        (None, None) => "none".to_owned(),
    };
    let kept_flags = values(
        kept.tail_flags.or(carried.map(|(_, flags)| flags)),
        companion(kept),
    );
    let kept_clause = match (kept.tail_flags, carried) {
        (Some(_), _) => format!(
            "the decoder kept {} from its later envelope at byte {kept_at}",
            spell_scope(kept)
        ),
        (None, Some((at, flags))) => format!(
            "its later envelope at byte {kept_at} stores no tail state, so the decoder kept {} from the earlier envelope at byte {at}",
            spell(flags)
        ),
        (None, None) if kept.companion_suppressed.is_some() => format!(
            "the decoder kept {} from its later envelope at byte {kept_at}",
            spell_scope(kept)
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
        .map(|scope| format!("at byte {}, {}", scope.byte_offset(), spell_scope(scope)))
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

/// Duplicate scope envelopes that admission did not decode.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SupersededScopeEnvelopes {
    /// Envelopes not decoded because the primary-indexed envelope of their
    /// record was, and that differ from it in payload, including their tail
    /// state, or, where several are history-bound, in their current or
    /// effective preceding history state.
    pub(crate) primary_indexed: usize,
    /// One note for each record whose envelopes differ only in their tail
    /// state bytes or lane flags, or whose Position envelopes were not decoded.
    pub(crate) tail_flags: Vec<String>,
}

impl SupersededScopeEnvelopes {
    pub(crate) fn losses(&self) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
        let code = crate::loss::F3dLossCode::FeatureScopeEnvelopeSuperseded;
        let primary_indexed = (self.primary_indexed != 0).then(|| code.note(format!(
            "{} duplicate feature scope envelope(s) differ from the primary-indexed envelope of their record and were not decoded.",
            self.primary_indexed
        )));
        primary_indexed.into_iter().chain(
            self.tail_flags
                .iter()
                .map(move |note| code.note(note.clone())),
        )
    }
}

/// How two same-index scope envelopes compare, from closest to farthest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EnvelopeComparison {
    /// One serialization of the same logical scope.
    Equivalent,
    /// The envelopes differ only in their tail state bytes or in the
    /// suppression flag of their Thread companion tail.
    StateBytes,
    /// The envelopes differ only in their tail state bytes and lane flags,
    /// or only some of them store tail state.
    TailFlags,
    Different,
}

/// The envelopes of `indices`, other than `keep`, that differ from `keep` in
/// payload or, with `histories`, in their current or effective preceding
/// history state.
fn envelopes_differing_from(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scopes: &[DesignParameterScope],
    indices: &[usize],
    keep: usize,
    histories: Option<&[crate::history_records::AsmHistory]>,
) -> Result<usize, CodecError> {
    let states = |index: usize| {
        let scope = &scopes[index];
        histories.map(|histories| {
            (
                scope.history_state_id(),
                crate::history_records::states::header_scope_previous_history_state_id(
                    scope, histories,
                ),
            )
        })
    };
    let mut differing = 0;
    for &index in indices {
        if index != keep
            && (states(index) != states(keep)
                || compare_scope_variant_payloads(ctx, &scopes[keep], &scopes[index])?
                    != EnvelopeComparison::Equivalent)
        {
            differing += 1;
        }
    }
    Ok(differing)
}

/// Compare two same-index scope envelopes after removing source-location,
/// dynamic-class and history-state fields. Source locations are the
/// `*_offset` and `*_offsets` fields, every integer `offset`, and the byte
/// positions `prefix_end` and `start_frame_end`.
fn compare_scope_variant_payloads(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    left: &DesignParameterScope,
    right: &DesignParameterScope,
) -> Result<EnvelopeComparison, CodecError> {
    let Some(mut left) = scope_variant_json(ctx, left)? else {
        return Ok(EnvelopeComparison::Different);
    };
    let Some(mut right) = scope_variant_json(ctx, right)? else {
        return Ok(EnvelopeComparison::Different);
    };
    strip_scope_variant_provenance(ctx, &mut left, true)?;
    strip_scope_variant_provenance(ctx, &mut right, true)?;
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

fn scope_variant_json(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scope: &DesignParameterScope,
) -> Result<Option<serde_json::Value>, CodecError> {
    use serde::de::DeserializeSeed;

    let Ok(text) = cadmpeg_core::serde_erase::to_json_string(scope) else {
        return Ok(None);
    };
    let mut refusal = None;
    let mut deserializer = serde_json::Deserializer::from_str(&text);
    let parsed = crate::design::json_value::ValueSeed {
        ctx,
        refusal: &mut refusal,
    }
    .deserialize(&mut deserializer)
    .and_then(|value| {
        deserializer.end()?;
        Ok(value)
    });
    match parsed {
        Ok(value) => Ok(Some(value)),
        Err(_) => match refusal {
            Some(error) => Err(error),
            None => Ok(None),
        },
    }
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
            // An integer `offset` is a byte location: the `offset` of a
            // located value (`Located`, `RecordedValue`) and of a Hole's
            // standard-name block. A float `offset` (an alignment vector) is
            // geometry and stays compared.
            let located = fields.get("offset").is_some_and(serde_json::Value::is_u64);
            fields.retain(|key, _| {
                if key.ends_with("_offset")
                    || key.ends_with("_offsets")
                    || (located && key == "offset")
                    || matches!(key.as_str(), "prefix_end" | "start_frame_end")
                {
                    return false;
                }
                if top_level
                    && matches!(
                        key.as_str(),
                        "id" | "class_tag"
                            | "source_kind"
                            | "frame_length"
                            | "history_state_id"
                            | "previous_history_state_id"
                            | "paired_class_tag"
                    )
                {
                    return false;
                }
                true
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

/// Skip the payload prologue at `at`: a leading-block presence byte, a property
/// presence byte, and the property block that byte gates. The leading-block
/// byte belongs to classes that write one, so this reader only steps over it.
pub(in crate::design::decode) fn payload_prologue(
    bytes: &[u8],
    at: usize,
    end: usize,
) -> Option<usize> {
    read_payload_prologue(bytes, at, end).map(|prologue| prologue.end)
}

pub(super) struct PayloadPrologue {
    pub(super) end: usize,
    pub(super) property_count: u32,
    pub(super) saved_hole_depth:
        Option<crate::records::identity::Located<cadmpeg_ir::scalar::FiniteReal>>,
}

pub(super) fn read_payload_prologue(
    bytes: &[u8],
    at: usize,
    end: usize,
) -> Option<PayloadPrologue> {
    fn graphic_ascii_at(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
        let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
        if !(1..=64).contains(&length) {
            return None;
        }
        let start = at.checked_add(4)?;
        let end = start.checked_add(length)?;
        let raw = bytes.get(start..end)?;
        raw.iter().all(u8::is_ascii_graphic).then_some((raw, end))
    }
    let bytes = bytes.get(..end)?;
    let mut cursor = at.checked_add(1)?;
    let present = *bytes.get(cursor)?;
    cursor = cursor.checked_add(1)?;
    let count = match present {
        0 => 0,
        1 => {
            let count = View::u32_le_at(bytes, cursor)?;
            cursor = cursor.checked_add(4)?;
            count
        }
        _ => return None,
    };
    if count > 16 {
        return None;
    }
    let mut saved_hole_depth = None;
    for _ in 0..count {
        let (key, after_key) = graphic_ascii_at(bytes, cursor)?;
        let (type_name, after_type) = graphic_ascii_at(bytes, after_key)?;
        match type_name {
            b"IntrinsicMetaTypeuint64" => {
                View::u64_le_at(bytes, after_type)?;
            }
            b"IntrinsicMetaTypedouble" if key == b"SavedHoleDepthInNonDistanceExtentsCase" => {
                let value =
                    cadmpeg_ir::scalar::FiniteReal::try_from(View::f64_le_at(bytes, after_type)?)
                        .ok()?;
                if saved_hole_depth
                    .replace(crate::records::identity::Located {
                        value,
                        offset: u64::try_from(after_type).ok()?,
                    })
                    .is_some()
                {
                    return None;
                }
            }
            _ => return None,
        }
        cursor = after_type.checked_add(8)?;
    }
    (cursor <= end).then_some(PayloadPrologue {
        end: cursor,
        property_count: count,
        saved_hole_depth,
    })
}

/// Every indexed-record header that can open a parameter scope: a scope is
/// delimited by two headers carrying its record index, so the last header of an
/// index opens nothing.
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

/// The tail length and the frame end of a rigid-group record whose frame
/// matches the ordinary layout up to an unadmitted tail.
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
    let stride = ordinary::SECOND_LOCATOR_REFERENCE - ordinary::FIRST_LOCATOR_REFERENCE;
    let typed_tail = crate::layout::assembly_typed_rigid_group_scope::LEN
        - crate::layout::assembly_typed_rigid_group_scope::SCOPE_TAIL;
    let known_tail = OrdinaryRigidGroupTail::lengths()
        .chain([typed_tail])
        .find_map(|tail_length| {
            let kind_end = paired.checked_sub(tail_length)?;
            let kind_at = kind_end.checked_sub(ordinary::SCOPE_TAIL - ordinary::KIND)?;
            let table = kind_at.checked_sub(ordinary::KIND - ordinary::REFERENCE_COUNT)?;
            if table < start.checked_add(ordinary::ZERO_RUN_8)?
                || View::u32_le_at(bytes, table)? != 0
            {
                return None;
            }
            let (kind, end) = lp_utf16_bounded(bytes.get(..paired)?, kind_at, 8..=8)?;
            if kind != "As-built" || end != kind_end {
                return None;
            }
            let guid_at =
                kind_at.checked_sub(ordinary::KIND - ordinary::JOINT_REFERENCE - stride)?;
            let guid_end = crate::design::decode::text::fixed_guid_end(bytes, guid_at)?;
            let padding = ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150;
            (guid_end.checked_add(padding)? == table
                && bytes.get(guid_end..table)?.iter().all(|byte| *byte == 0))
            .then_some(tail_length)
        });
    if let Some(tail_length) = known_tail {
        return Some((tail_length, paired));
    }
    let prologue_shift = if crate::bytes::local_reference_target(
        bytes,
        start.checked_add(ordinary::PATHLESS_LOCATOR_REFERENCE)?,
        false,
    )
    .is_some()
    {
        0
    } else if crate::bytes::local_reference_target(
        bytes,
        start.checked_add(alternate::PATHLESS_LOCATOR_REFERENCE)?,
        false,
    )
    .is_some()
    {
        alternate::PATHLESS_LOCATOR_REFERENCE - ordinary::PATHLESS_LOCATOR_REFERENCE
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
    let target =
        |at| crate::bytes::local_reference_target(bytes, at, false).is_some_and(|value| value != 0);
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
    ) || bytes
        .get(
            start
                .checked_add(ordinary::ZERO_RUN_33)?
                .checked_add(prologue_shift)?
                ..start
                    .checked_add(ordinary::LOCATOR_COUNT)?
                    .checked_add(prologue_shift)?,
        )?
        .iter()
        .any(|byte| *byte != 0)
        || (0..members).any(|member| !target(first + member * stride))
        || !target(joint)
        || crate::design::decode::text::fixed_guid_end(bytes, joint.checked_add(stride)?)?
            .checked_add(ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150)?
            != table
        || bytes
            .get(
                start
                    .checked_add(ordinary::ZERO_RUN_150)?
                    .checked_add(shift)?..table,
            )?
            .iter()
            .any(|byte| *byte != 0)
        || View::u32_le_at(bytes, table)? != 0
    {
        return None;
    }
    Some((paired.checked_sub(kind_end)?, paired))
}

/// The tail offsets of the timeline state of a feature item tail.
#[derive(Debug, Clone, Copy)]
pub(super) struct TailStateAt {
    /// Tail offset of the three state bytes.
    pub(super) state: usize,
    /// Tail offset of the no-result flag; the rolled-back flag follows it.
    pub(super) flags: usize,
}

/// The timeline state at the offsets `at` of the tail that starts at
/// `kind_end`.
fn tail_flags_at(
    bytes: &[u8],
    kind_end: usize,
    at: TailStateAt,
) -> Option<scope::DesignScopeTailFlags> {
    let state = kind_end.checked_add(at.state)?;
    let flags = kind_end.checked_add(at.flags)?;
    let bit = |at: usize| match bytes.get(at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let stored: [u8; 3] = bytes.get(state..state.checked_add(3)?)?.try_into().ok()?;
    Some(scope::DesignScopeTailFlags {
        suppression: [stored[0] != 0, stored[1] != 0],
        unevaluated: stored[2] != 0,
        wide_state: stored
            .iter()
            .any(|byte| *byte > 1)
            .then_some(cadmpeg_ir::native::bytes::NativeBytes::new(stored)),
        state_offset: u64_from_index(state),
        no_result: bit(flags)?,
        rolled_back: bit(flags.checked_add(1)?)?,
        no_result_offset: u64_from_index(flags),
        envelope_offset: None,
    })
}

/// The feature scope base type, whose version adds the null reference slot to
/// the item tail.
pub(crate) const SCOPE_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
/// The base type that feature scopes and occurrence relations share, whose
/// version adds one byte `01` to the item tail and to the relation.
pub(crate) const ITEM_BASE_TYPE_GUID: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";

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
    /// The form that the versions of the two base types select. `None` when a
    /// base type has no row or two rows, or when the pair of versions has no
    /// specified form.
    pub(in crate::design::decode) fn of(meta: &crate::metastream::MetaStream) -> Option<Self> {
        let version = |guid: &str| {
            let mut rows = meta.types.iter().filter(|row| {
                row.module == crate::records::entity_header::DESIGN_MODULE_FUSION
                    && row.type_guid.as_str().eq_ignore_ascii_case(guid)
            });
            let version = rows.next()?.version;
            rows.next().is_none().then_some(version)
        };
        match (
            version(SCOPE_BASE_TYPE_GUID)?,
            version(ITEM_BASE_TYPE_GUID)?,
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
        (tail.len() == length + 2 * label)
            .then(|| plain_scope_tail(bytes, kind_end, paired_at, None))
            .flatten()
            .map(|tail| tail.state)
    };
    let at = match form {
        ItemForm::Unslotted => typed_scope_tail(bytes, kind_end, paired_at, false, label)
            .or_else(|| unslotted_scope_tail(tail, label)),
        ItemForm::Slotted => plain(crate::layout::unslotted_item_tail::LEN + 1),
        ItemForm::Marked => plain(named_tail::LEN),
    }?;
    tail_flags_at(bytes, kind_end, at)
}

/// The timeline state offsets of the 76-byte tail, which is the plain 77-byte
/// form without the zero byte of its null reference slot, after a custom label
/// of `label` code units.
fn unslotted_scope_tail(tail: &[u8], label: usize) -> Option<TailStateAt> {
    use crate::layout::unslotted_item_tail as unslotted;
    if tail.len() != unslotted::LEN + 2 * label {
        return None;
    }
    let (before, after) = tail.split_at(unslotted::PREVIOUS_HISTORY_STATE_ID + 2 * label);
    let slotted = [before, &[0], after].concat();
    let mut at = plain_scope_tail(&slotted, 0, slotted.len(), None)?.state;
    at.flags -= 1;
    Some(at)
}

/// The timeline state offsets of a typed-reference tail in the 196-byte form,
/// or the Assemble form with one more typed reference.
fn typed_scope_tail(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    extended: bool,
    label_units: usize,
) -> Option<TailStateAt> {
    use crate::bytes::typed_local_reference_target as target;
    let tail = bytes.get(kind_end..paired_at)?;
    let label = label_units.checked_mul(2)?;
    let first = typed_tail::FIRST_REFERENCE.checked_add(label)?;
    let shift = label + usize::from(extended) * crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
    let counts = if label_units == 0 {
        tail.get(typed_tail::ZERO_WORD..typed_tail::STATE_BYTES)? == [0; 12]
    } else {
        tail_label(tail, 0)?.1 == typed_tail::ZERO_COUNT + label
            && tail.get(typed_tail::ZERO_COUNT + label..typed_tail::STATE_BYTES + label)? == [0; 4]
    };
    let state = tail.get(typed_tail::STATE_BYTES + label..first)?;
    let no_result = *tail.get(typed_tail::NO_RESULT_FLAG + shift)?;
    let rolled_back = *tail.get(typed_tail::ROLLED_BACK_FLAG + shift)?;
    (tail.len() == typed_tail::LEN + shift
        && counts
        && no_result <= 1
        && rolled_back <= 1
        && (no_result == 1 || state == [0; 3])
        && target(tail, first).is_some()
        && (!extended || target(tail, typed_tail::PREVIOUS_HISTORY_STATE_ID + label).is_some())
        && target(tail, typed_tail::SECOND_REFERENCE + shift).is_some()
        && target(tail, typed_tail::THIRD_REFERENCE + shift).is_some()
        && tail.get(typed_tail::THIRD_ZERO_RUN_2 + shift..typed_tail::LEN + shift)? == [0; 2])
        .then_some(TailStateAt {
            state: typed_tail::STATE_BYTES + label,
            flags: typed_tail::NO_RESULT_FLAG + shift,
        })
}

#[cfg(test)]
pub(crate) fn parse_parameter_scope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &crate::records::references::DesignClassTag,
    byte_offset: u64,
) -> Result<Option<DesignParameterScope>, CodecError> {
    parse_parameter_scope_with_type_guid(bytes, records, record_index, class_tag, byte_offset, None)
}

pub(in crate::design::decode) fn parse_parameter_scope_with_type_guid(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &crate::records::references::DesignClassTag,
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
}

/// Parse a scope with the type GUID of its class and the version of the
/// operation base type.
pub(super) fn parse_registered_parameter_scope(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    record_index: u32,
    class_tag: &crate::records::references::DesignClassTag,
    byte_offset: u64,
    type_guid: Option<&str>,
    operation_base: Option<u32>,
) -> Result<Option<DesignParameterScope>, CodecError> {
    (|| {
        let start = usize::try_from(byte_offset).ok()?;
        let paired_at = records.first_at_or_after(start.checked_add(11)?, record_index)?;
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
        let kind_offsets = (start.checked_add(11)?..paired_at)
            .rev()
            .take(590 + 4 + 2 * 256)
            .rev()
            .take_while(|at| *at < kind_scan_end);
        let move_face_frame = type_family.as_ref().map_or_else(
            || {
                kind_offsets.clone().any(|at| {
                    crate::bytes::lp_utf16_bounded_view_no_control(bytes, at, 1..=256).is_some_and(
                        |(kind_view, _)| {
                            let kind = kind_view.to_owned_string();
                            scope_feature_kind(&kind, None)
                                == Some(scope::DesignFeatureKind::MoveFace)
                        },
                    )
                })
            },
            |family| *family == scope::DesignFeatureKind::MoveFace,
        );
        for at in kind_offsets {
            let Some((kind_view, kind_end)) =
                crate::bytes::lp_utf16_bounded_view_no_control(bytes, at, 1..=256)
            else {
                continue;
            };
            let Some(tail_length) = paired_at.checked_sub(kind_end) else {
                continue;
            };
            let kind = kind_view.to_owned_string();
            let selected = scope_feature_kind(&kind, type_family.as_ref());
            // The null GUID of a Position suffix is not the scope's kind.
            if kind == super::position::NULL_GUID
                && selected
                    .as_ref()
                    .is_some_and(|kind| kind.as_str() == super::position::KIND)
            {
                continue;
            }
            let kind = selected
                .as_ref()
                .map_or(kind.as_str(), scope::DesignFeatureKind::as_str);
            if move_face_frame
                && !at.checked_sub(4).is_some_and(|end| {
                    (start + 11..end).any(|count_at| {
                        View::u32_le_at(bytes, count_at)
                            .and_then(|count| usize::try_from(count).ok())
                            .is_some_and(|count| {
                                [11, crate::bytes::TYPED_LOCAL_REFERENCE_LEN]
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
            let fixed_tail = matches!(tail_length, 72 | 76 | 77 | 78 | 82 | 87 | 88 | 104 | 110)
                || (kind == "Canvas"
                    && (exact_canvas_scope_tail(bytes.get(kind_end..paired_at)?, record_index)
                        || exact_typed_canvas_scope_tail(bytes.get(kind_end..paired_at)?)));
            let fixed_tail = fixed_tail
                || (kind == "Hole"
                    && reciprocal_hole_tail(bytes.get(kind_end..paired_at)?, record_index)
                        .is_some());
            if fixed_tail
                && parameter_scope_tail_length_is_valid(kind, tail_length)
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
            let Some(unlabeled_length) = tail_length.checked_sub(label_units * 2) else {
                continue;
            };
            if kind != "Canvas"
                && typed_scope_previous_history_offset(kind, unlabeled_length).is_some()
            {
                let extended = unlabeled_length != typed_tail::LEN;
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
                && tail_length <= 590
                && (plain_scope_tail(bytes, kind_end, paired_at, None).is_some_and(|tail| {
                    extended_named || tail.references.extra_bytes() == Some(0)
                }) || (kind == "Hole"
                    && named_reciprocal_hole_history(
                        bytes.get(kind_end..paired_at)?,
                        record_index,
                    )
                    .is_some()));
            // An unlabeled tail can carry associated references and a closing
            // reference too (a joint whose second connector is its component's
            // origin); no fixed length describes it.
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
        // The prefix must end at the scope's own one-member reference table.
        let type_family = type_family.filter(|_| {
            paste_table_at.is_none_or(|table_at| table_at.checked_add(4 + 11 + 4) == Some(kind_at))
        });
        let kind = scope_feature_kind(&kind_text, type_family.as_ref())?;
        let source_kind = (kind_text != kind.as_str()
            || kind == scope::DesignFeatureKind::PathPattern)
            .then_some(kind_text);
        let label_bytes = label_units.checked_mul(2)?;
        let label = if label_units > 0 {
            let (value, _) = tail_label(bytes.get(..paired_at)?, kind_end)?;
            Some(crate::records::identity::Located {
                value,
                offset: u64::try_from(kind_end.checked_add(named_tail::LABEL_LENGTH + 4)?).ok()?,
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
        // Every reference in one scope frame uses one spelling; the typed
        // tail selects the 51-byte typed reference-table entries.
        let typed_canvas =
            kind == scope::DesignFeatureKind::Canvas && tail_length == typed_canvas_tail::LEN;
        let typed_references = matches!(
            tail_form,
            ScopeTailForm::TypedFixed | ScopeTailForm::TypedExtended
        ) || typed_canvas;
        let stride = if typed_references {
            crate::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            11
        };
        let mut reference_table = None;
        for count_at in start + 11..reference_table_end {
            let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
            let empty_position_table = kind.as_str() == super::position::KIND
                && history_state_id.is_none()
                && count_at.checked_add(4) == Some(reference_table_end)
                && super::position::empty_reference_table_at(bytes, count_at, operation_base);
            if !empty_position_table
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
            let first = count_at.checked_add(4)?;

            let mut members = Vec::new();

            let mut offsets = Vec::new();
            for ordinal in 0..count {
                let marker = first.checked_add(ordinal.checked_mul(stride)?)?;
                let member = if typed_canvas {
                    if count == 2 {
                        let guid = if ordinal == 0 {
                            "5A1BF548-241F-46FD-9FB5-E4B05126EB9D"
                        } else {
                            "7B6C3C2D-4096-4E6D-B225-699E8C2D9355"
                        };
                        typed_canvas_reference(bytes, marker, guid)
                    } else {
                        None
                    }
                } else if typed_references {
                    crate::bytes::typed_local_reference_target(bytes, marker)
                } else if bytes.get(marker) == Some(&1)
                    && bytes.get(marker + 5..marker + 11)? == [0; 6]
                {
                    View::u32_le_at(bytes, marker + 1)
                } else {
                    None
                };
                let Some(member) = member else {
                    members.clear();
                    break;
                };
                members.push(member);
                offsets.push(u64::try_from(marker + 1).ok()?);
            }
            if members.len() == count
                && reference_table
                    .replace((count_at, members, offsets))
                    .is_some()
            {
                return None;
            }
        }
        if reference_table.is_none() && kind == scope::DesignFeatureKind::AsBuilt {
            use crate::layout::assembly_rigid_as_built_scope as ordinary;
            let guid_padding = ordinary::REFERENCE_COUNT - ordinary::ZERO_RUN_150;
            let frame_length = u64::try_from(paired_at.checked_sub(start)?).ok()?;
            let layout = RigidGroupLayout::new(frame_length, u64::try_from(tail_length).ok()?)?;
            let typed = layout.stride == crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
            if !typed && OrdinaryRigidGroupTail::read(bytes.get(kind_end..paired_at)?).is_none() {
                return None;
            }
            let target = |at| {
                crate::bytes::local_reference_target(bytes, at, typed).filter(|target| *target != 0)
            };
            let pathless_at = start.checked_add(layout.pathless_reference)?;
            let count_at = start.checked_add(layout.empty_table)?;
            let first = start.checked_add(layout.first_reference)?;
            let members_end = first.checked_add(layout.members.checked_mul(layout.stride)?)?;
            if !layout.prologue_matches(View::over_retained(bytes.get(start..paired_at)?))
                || target(pathless_at).is_none()
                || bytes.get(
                    pathless_at.checked_add(layout.stride)?..start.checked_add(layout.count_at)?,
                )? != [0; 4]
                || usize::try_from(View::u32_le_at(bytes, start.checked_add(layout.count_at)?)?)
                    .ok()?
                    != layout.members
                || (0..layout.members)
                    .any(|member| target(first + member * layout.stride).is_none())
                || target(members_end).is_none()
                || crate::design::decode::text::fixed_guid_end(
                    bytes,
                    members_end.checked_add(layout.stride)?,
                )?
                .checked_add(guid_padding)?
                    != count_at
                || bytes
                    .get(count_at.checked_sub(guid_padding)?..count_at)?
                    .iter()
                    .any(|byte| *byte != 0)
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
        .and_then(|at| tail_flags_at(bytes, kind_end, at));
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
            match exact_edge_flange_operation(
                bytes,
                start,
                paired_at,
                class_tag.as_str(),
                paired_class_tag,
                reference_members,
            ) {
                Ok(operation) => operation,
                Err(error) => return Some(Err(error)),
            }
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
        // A `Sketch` scope carries either the single entity-suffix reference form
        // or, when the stream's sketch entity headers use the `EntityGenesis`
        // form, the generic ordered reference table. Both parse here; the entity
        // binding in `decode_parameter_scopes` requires a unique suffix match.
        let extrude_prologue = if family == Some(DesignFeatureFamily::Extrude) {
            // The generic scope envelope is independently self-delimiting. An
            // unrecognized Extrude prologue therefore withholds only the typed
            // fields, not the scope and its ordered reference table.
            if typed_references {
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
                    ExtrudeScopeSpan {
                        start,
                        paired_at,
                        canonical_frame_length,
                    },
                    class_tag.as_str(),
                    paired_class_tag,
                    *reference_count_at,
                    reference_members,
                )
            }
        } else {
            None
        };
        let extrude_walls = extrude_prologue
            .as_ref()
            .filter(|prologue| stores_wall_block(prologue, typed_references))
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
            exact_long_coil_transform(bytes, start, paired_at, &kind, reference_members)
        } else {
            None
        };
        let coil = if family == Some(DesignFeatureFamily::Coil) {
            Some(coil::DesignCoilScope {
                operation: coil_discriminators.as_ref().map(|fields| {
                    crate::records::identity::RecordedValue {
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
                        Some(offset) => crate::records::identity::MaybeRecordedValue::Located(
                            crate::records::identity::RecordedValue { value, offset },
                        ),
                        None => crate::records::identity::MaybeRecordedValue::Unlocated(value),
                    })
                }),
                section_placement: coil_discriminators.as_ref().and_then(|fields| {
                    let value = fields.section_placement?;
                    Some(match fields.section_placement_offset {
                        Some(offset) => crate::records::identity::MaybeRecordedValue::Located(
                            crate::records::identity::RecordedValue { value, offset },
                        ),
                        None => crate::records::identity::MaybeRecordedValue::Unlocated(value),
                    })
                }),
                clockwise: coil_discriminators.as_ref().map(|fields| {
                    match fields.clockwise_offset {
                        Some(offset) => crate::records::identity::MaybeRecordedValue::Located(
                            crate::records::identity::RecordedValue {
                                value: fields.clockwise,
                                offset,
                            },
                        ),
                        None => crate::records::identity::MaybeRecordedValue::Unlocated(
                            fields.clockwise,
                        ),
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
                .map(|(value, offset)| crate::records::identity::Located { value, offset }),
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
            reference_members: crate::records::identity::ReferenceRun::located(located_references),
            payload: match kind {
                scope::DesignFeatureKind::SurfaceStitch => {
                    scope::DesignScopePayload::SurfaceStitch(surface_stitch_operation?)
                }
                scope::DesignFeatureKind::SurfaceRuled => {
                    scope::DesignScopePayload::SurfaceRuled(ruled_surface_operation?)
                }
                scope::DesignFeatureKind::Combine => scope::DesignScopePayload::Combine(
                    crate::records::feature::combine::DesignCombineScope {
                        operation: None,
                        named_tail: named_references,
                    },
                ),
                scope::DesignFeatureKind::BoundaryFill => scope::DesignScopePayload::BoundaryFill(
                    crate::records::feature::boundary_fill::DesignBoundaryFillScope {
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
            scope.companion_suppressed = Some(crate::records::identity::Located {
                value: companion.suppressed,
                offset: u64_from_index(kind_end.checked_add(companion.flag)?),
            });
        } else if reciprocal_hole_history.is_some() {
            let [(first_at, first), (second_at, second)] = reciprocal_hole_flags(bytes, &scope)?;
            // With a Thread member the second flag belongs to the Thread.
            let threaded = scope.reciprocal_hole_member_count() == Some(2);
            scope.companion_suppressed = Some(crate::records::identity::Located {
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
        Some(Ok(scope))
    })()
    .transpose()
}

/// The preceding-history offset of a Hole tail that lists the Hole, and the
/// Thread that owns it when one does, before its companion chain.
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
    /// Length of one marked record reference.
    const REFERENCE: usize = 11;
    /// The zero byte, suppression flag, and zero byte after the members.
    const FLAG_RUN: usize = 3;
    /// The preceding history state, two epochs, and the duration.
    const HISTORY_RUN: usize = 20;
    let reference = |at| super::shared_frames::marked_record_reference(tail, at);
    let flag = |at| tail.get(at).is_some_and(|byte| *byte <= 1);
    let self_at = count_at.checked_add(hole_tail::SELF_REFERENCE - hole_tail::MEMBER_COUNT)?;
    let thread = match View::u32_le_at(tail, count_at)? {
        1 => None,
        2 => Some(reference(self_at + REFERENCE).filter(|thread| *thread > 3 && *thread != hole)?),
        _ => return None,
    };
    let members_end = self_at + REFERENCE * (1 + usize::from(thread.is_some()));
    if reference(self_at)? != hole
        || tail.get(members_end) != Some(&0)
        || !flag(members_end + 1)
        || tail.get(members_end + 2) != Some(&0)
    {
        return None;
    }
    let first_at = members_end + FLAG_RUN;
    let first = reference(first_at)?;
    if thread.is_some_and(|thread| thread.checked_sub(1) != Some(first)) {
        return None;
    }
    let after_first = first_at + REFERENCE;
    let history_at = match tail.get(after_first)? {
        0 => after_first + 1,
        _ => {
            reference(after_first)?;
            after_first + REFERENCE
        }
    };
    let duration = View::f64_le_at(tail, history_at + 8)?;
    let second_at = history_at + HISTORY_RUN;
    let marker_at = second_at + REFERENCE;
    let marker = usize::from(
        suppression_padding == 1
            && thread.is_some()
            && tail.len() == marker_at + marked_tail_end::LEN
            && tail.get(marker_at + marked_tail_end::MARKER)
                == Some(&marked_tail_end::MARKER_VALUE),
    );
    let flag_at = marker_at + marker * marked_tail_end::SECOND_SUPPRESSION_FLAG;
    let third_at = flag_at + 1 + suppression_padding;
    let closing_at = third_at + REFERENCE;
    (duration.is_finite()
        && duration >= 0.0
        && reference(second_at)? == first.checked_sub(1)?
        && flag(flag_at)
        && tail
            .get(flag_at + 1..third_at)?
            .iter()
            .all(|byte| *byte == 0)
        && reference(third_at)? == first.checked_sub(2)?
        && reference(closing_at)? == hole
        && tail.get(closing_at + REFERENCE) == Some(&0)
        && tail.len() == closing_at + REFERENCE + 1)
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
    // A Thread stored with a live Hole is its own suppression state; a live
    // Thread under a suppressed Hole is the conflict.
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

/// Gives each Thread member of a reciprocal Hole tail the Thread flag of that
/// tail when the Thread scope stores no suppression of its own, and notes a
/// Thread flag that disagrees with the Thread scope or names no Thread scope.
fn bind_reciprocal_hole_thread_suppression(
    bytes: &[u8],
    scopes: &mut [DesignParameterScope],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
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
    // The Hole, marker and Thread flag of each Thread member, when every
    // reciprocal Hole tail that names it agrees.
    let mut forms = std::collections::HashMap::<u32, Option<(u32, bool, bool)>>::new();
    for (_, thread, _, _, form) in &members {
        forms
            .entry(*thread)
            .and_modify(|agreed| {
                if *agreed != Some(*form) {
                    *agreed = None;
                }
            })
            .or_insert(Some(*form));
    }
    for (hole, thread, flag_at, suppressed, _) in members {
        let mut bound = false;
        for scope in scopes.iter_mut().filter(|scope| {
            scope.kind() == scope::DesignFeatureKind::Thread && scope.record_index == thread
        }) {
            bound = true;
            if let Some(Some((named, true, false))) = forms.get(&thread) {
                if ambiguous_thread_flag_hole(bytes, scope) == Some(*named) {
                    let first_at = scope.feature_ordinal_offset()
                        + u64_from_index(crate::layout::thread_hole_companion_tail::FLAGS);
                    let marked_at = scope.feature_ordinal_offset()
                        + u64_from_index(super::thread::MARKED_ACTIVE_FLAG);
                    scope.companion_suppressed = Some(crate::records::identity::Located {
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
                    scope.companion_suppressed = Some(crate::records::identity::Located {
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
        let flag_at = scope.feature_ordinal_offset()
            + u64_from_index(crate::layout::thread_hole_companion_tail::FLAGS);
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
            "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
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

enum NamedScopeReference {
    Null,
    Local(crate::records::identity::Located<u32>),
}

impl NamedScopeReference {
    fn into_local(self) -> Option<crate::records::identity::Located<u32>> {
        match self {
            Self::Null => None,
            Self::Local(reference) => Some(reference),
        }
    }
}

fn named_scope_reference(bytes: &[u8], cursor: &mut usize) -> Option<NamedScopeReference> {
    let start = *cursor;
    match crate::bytes::take_reference(bytes, cursor)? {
        crate::bytes::Reference::Null => Some(NamedScopeReference::Null),
        crate::bytes::Reference::Local {
            target,
            inline_type_guid: None,
        } if cursor.checked_sub(start) == Some(11) => {
            let value = u32::try_from(target).ok().filter(|value| *value != 0)?;
            Some(NamedScopeReference::Local(
                crate::records::identity::Located {
                    value,
                    offset: u64_from_index(start.checked_add(1)?),
                },
            ))
        }
        _ => None,
    }
}

/// The custom label of a scope tail: after a nonzero ordinal and a zero
/// word, an LP-UTF16 string of 1 to 256 code units without control
/// characters. Returns the label and the tail-relative end of its text.
pub(super) fn tail_label(bytes: &[u8], kind_end: usize) -> Option<(String, usize)> {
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

/// A parameter-scope tail in the plain reference spelling.
struct PlainScopeTail {
    references: scope::DesignNamedScopeReferences,
    /// Tail offset of the preceding history-state identity.
    previous_history_state_id: usize,
    /// The timeline state offsets.
    state: TailStateAt,
}

/// `assemble` is the record index of an `Assemble` scope of the registered
/// assembly type, whose short tail can also store two associated references,
/// the first naming the scope, and a closing reference to the scope.
fn plain_scope_tail(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    assemble: Option<u32>,
) -> Option<PlainScopeTail> {
    let bytes = bytes.get(..paired_at)?;
    let label_end = if View::u32_le_at(bytes, kind_end.checked_add(named_tail::LABEL_LENGTH)?)? == 0
    {
        if View::u32_le_at(bytes, kind_end)? == 0
            || bytes.get(
                kind_end.checked_add(named_tail::ZERO_WORD)?
                    ..kind_end.checked_add(named_tail::LABEL_LENGTH)?,
            )? != [0; 4]
        {
            return None;
        }
        named_tail::ASSOCIATED_COUNT
    } else {
        tail_label(bytes, kind_end)?.1
    };
    let mut cursor = kind_end.checked_add(label_end)?;
    let count = usize::try_from(View::u32_le_at(bytes, cursor)?).ok()?;
    cursor = cursor.checked_add(4)?;
    if count > paired_at.checked_sub(cursor)? / 11 {
        return None;
    }
    let mut associated = Vec::with_capacity(count);
    for _ in 0..count {
        associated.push(named_scope_reference(bytes, &mut cursor)?.into_local()?);
    }
    let state_at = cursor;
    let state_end = cursor.checked_add(named_tail::FIRST_REFERENCE - named_tail::STATE_BYTES)?;
    let state = bytes.get(cursor..state_end)?;
    cursor = state_end;
    named_scope_reference(bytes, &mut cursor)?.into_local()?;
    let head = PlainScopeTailHead {
        associated,
        state_at,
        state,
        slot_at: cursor,
    };
    sole(OptionalTailReference::ALL.into_iter().filter_map(|slot| {
        plain_scope_tail_after_slot(bytes, kind_end, paired_at, assemble, &head, slot)
    }))
}

/// The fields of a plain scope tail before the reference slot.
struct PlainScopeTailHead<'a> {
    associated: Vec<crate::records::identity::Located<u32>>,
    state_at: usize,
    state: &'a [u8],
    slot_at: usize,
}

/// The rest of a plain scope tail after the first tail reference, read with
/// the reference slot form `slot`.
fn plain_scope_tail_after_slot(
    bytes: &[u8],
    kind_end: usize,
    paired_at: usize,
    assemble: Option<u32>,
    head: &PlainScopeTailHead<'_>,
    slot: OptionalTailReference,
) -> Option<PlainScopeTail> {
    let PlainScopeTailHead {
        associated,
        state_at,
        state,
        slot_at,
    } = head;
    let (associated, state_at, slot_at) = (associated.as_slice(), *state_at, *slot_at);
    if !slot.stored(bytes, slot_at) {
        return None;
    }
    let mut cursor = slot_at;
    let middle = match slot {
        OptionalTailReference::Absent => None,
        OptionalTailReference::Null => {
            named_scope_reference(bytes, &mut cursor)?;
            None
        }
        OptionalTailReference::Present => {
            Some(named_scope_reference(bytes, &mut cursor)?.into_local()?)
        }
    };
    let previous_history_state_id = cursor.checked_sub(kind_end)?;
    let epoch_at =
        cursor.checked_add(named_tail::EVALUATION_EPOCH - named_tail::PREVIOUS_HISTORY_STATE_ID)?;
    let duration_at =
        epoch_at.checked_add(named_tail::EVALUATION_DURATION - named_tail::EVALUATION_EPOCH)?;
    if !View::f64_le_at(bytes, duration_at)?.is_finite() {
        return None;
    }
    let second_epoch_at = duration_at
        .checked_add(named_tail::SECOND_EVALUATION_EPOCH - named_tail::EVALUATION_DURATION)?;
    cursor = second_epoch_at
        .checked_add(named_tail::SECOND_REFERENCE - named_tail::SECOND_EVALUATION_EPOCH)?;
    named_scope_reference(bytes, &mut cursor)?.into_local()?;
    let flags = named_tail::THIRD_REFERENCE - named_tail::LANE_FLAGS;
    let flag = |at: usize| bytes.get(at).is_some_and(|flag| *flag <= 1);
    let close = |mut at: usize| {
        named_scope_reference(bytes, &mut at)?.into_local()?;
        let closing = named_scope_reference(bytes, &mut at)?.into_local();
        (bytes.get(at) == Some(&0) && at.checked_add(1)? == paired_at).then_some(closing)
    };
    // The 78-byte form stores `01` before the no-result and rolled-back
    // flags; the 77-byte form omits it and has no extra references, except in
    // the short closing form of an `Assemble` scope. Only the 78-byte form and
    // that form store a reference in the slot, and only that form omits it.
    let long_form = (slot != OptionalTailReference::Absent
        && bytes.get(cursor) == Some(&1)
        && flag(cursor + 1)
        && flag(cursor + 2))
    .then(|| close(cursor + flags))
    .flatten();
    let (closing, no_result_at) = match long_form {
        Some(closing) => (closing, cursor.checked_add(1)?),
        None => {
            if !flag(cursor) || !flag(cursor + 1) {
                return None;
            }
            let closing = close(cursor + flags - 1)?;
            let assemble_closing = assemble.is_some_and(|scope| {
                matches!(associated, [first, _] if first.value == scope)
                    && closing
                        .as_ref()
                        .is_some_and(|closing| closing.value == scope)
            });
            if !((associated.is_empty()
                && closing.is_none()
                && slot == OptionalTailReference::Null)
                || assemble_closing)
            {
                return None;
            }
            (closing, cursor)
        }
    };
    if *bytes.get(no_result_at)? == 0 && *state != [0; 3] {
        return None;
    }
    Some(PlainScopeTail {
        references: scope::DesignNamedScopeReferences {
            associated: associated.to_vec(),
            middle,
            closing,
        },
        previous_history_state_id,
        state: TailStateAt {
            state: state_at.checked_sub(kind_end)?,
            flags: no_result_at.checked_sub(kind_end)?,
        },
    })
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
        .checked_sub(2 * MARKED_REFERENCE_LEN)
        .and_then(|at| tail.get(at..))
    {
        if mirror_operands
            && references.len() == 2 * MARKED_REFERENCE_LEN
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
    named_scope_reference(bytes, &mut cursor)?.into_local()?;
    (flag(no_result_at)
        && flag(no_result_at + suffix::ROLLED_BACK)
        && bytes.get(cursor..)? == [0; 2]
        && (bytes.get(no_result_at) == Some(&1) || state == [0; 3]))
        .then(|| TailStateAt {
            state: named_tail::STATE_BYTES,
            flags: no_result_at - kind_end,
        })
}

/// Type a scope from its class type GUID when that GUID is listed. A
/// `PathPattern` scope is selected only by its class GUID.
pub(in crate::design) fn scope_feature_kind(
    stored: &str,
    type_family: Option<&scope::DesignFeatureKind>,
) -> Option<scope::DesignFeatureKind> {
    let literal = scope::DesignFeatureKind::try_from(stored.to_owned()).ok()?;
    Some(match (literal, type_family) {
        (_, Some(family)) => family.clone(),
        (
            scope::DesignFeatureKind::PathPattern | scope::DesignFeatureKind::SilhouetteSplit,
            None,
        ) => scope::DesignFeatureKind::native(stored),
        (literal, None) => literal,
    })
}

pub(crate) fn parameter_scope_payload_length(scope: &DesignParameterScope) -> Option<u64> {
    let kind_bytes = u64::try_from(scope.source_kind_name().encode_utf16().count())
        .ok()?
        .checked_mul(2)?;
    let label_bytes = u64::try_from(
        scope
            .label
            .as_ref()
            .map_or(0, |label| label.value.encode_utf16().count()),
    )
    .ok()?
    .checked_mul(2)?;
    scope
        .frame_length()
        .checked_sub(kind_bytes)?
        .checked_sub(label_bytes)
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
        Option<crate::records::feature::patterns::DesignRectangularPatternConstruction>,
        CodecError,
    >,
    scope: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    Option<crate::records::feature::patterns::DesignRectangularPatternConstruction>,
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
