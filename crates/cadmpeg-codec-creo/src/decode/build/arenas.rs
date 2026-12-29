// SPDX-License-Identifier: Apache-2.0
//! Native reference-geometry and model-namespace arena emission.

use crate::decode::native::CreoArena;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;

use crate::container::ContainerScan;

use super::super::coverage::source_section_ref;
use super::super::expanded::{
    fc05_circle_records, fc05_cylinder_cap_pair_records, feature_surface_replay_associations,
};
use super::super::native::emit_arena;
use super::super::native::{annotate, emit_uniform, store_arena, UniformArena};
use super::super::records::family_table_record;
use super::super::records::CreoSurfaceRowRecord;
use super::super::records::{
    cross_section_curve_row_records, curve_expression_records, curve_parameter_records,
    curve_prototype_records, curve_prototype_topology_records, curve_topology_row_records,
    datum_cylinder_records, datum_plane_records, depdb_recipe_row_records, face_component_records,
    fc_curve_coordinate_records, feature_affected_id_records, feature_choice_field_records,
    feature_choice_records, feature_definition_records, feature_entity_records,
    feature_entity_reference_records, feature_entity_table_records, feature_geometry_table_records,
    feature_loop_history_entry_records, feature_loop_restore_direction_records,
    feature_operation_state_records, feature_placement_instruction_records,
    feature_reference_name_records, feature_replay_affected_id_records,
    feature_revolution_extent_records, feature_row_records, feature_section_transform_records,
    half_edge_records, half_edge_vertex_incidence_records, loop_array_frame_records,
    loop_array_record_records, loop_records, outline_plane_records, pcurve_endpoint_records,
    plane_envelope_records, plane_local_system_records, prototype_pcurve_records,
    reference_circle_records, reference_conic_records, reference_ellipse_records,
    reference_line_records, sketch_records, surface_contour_records,
    surface_merge_replay_affected_id_records, surface_parameter_records, surface_prototype_records,
    surface_row_records, tabulated_cylinder_curve_replay_records, topological_vertex_records,
};
use super::super::surfaces::brep::BrepTransferDiagnostics;

pub(super) fn emit_reference_arenas(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::ReferenceLines,
            records: &reference_line_records(scan),
            id: |record| &record.id,
            stream: |_| "MdlRefInfo",
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "reference_line_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::ReferenceCircles,
            records: &reference_circle_records(scan),
            id: |record| &record.id,
            stream: |_| "MdlRefInfo",
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "reference_circle_record",
            exactness: Exactness::Derived,
        },
    )?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::ReferenceConics,
            records: &reference_conic_records(scan),
            id: |record| &record.id,
            stream: |_| "MdlRefInfo",
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "reference_conic_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::ReferenceEllipses,
            records: &reference_ellipse_records(scan),
            id: |record| &record.id,
            stream: |_| "MdlRefInfo",
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "reference_ellipse_carrier",
            exactness: Exactness::Derived,
        },
    )?;
    Ok(())
}

/// The first row of each surface id, in the order the streams are read. Each
/// later row with that id is read and not stated, and is charged with its
/// stream and offset (CADIR §2.2).
fn first_surface_rows<'a>(
    rows: Vec<CreoSurfaceRowRecord<'a>>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<CreoSurfaceRowRecord<'a>> {
    let mut stated = std::collections::BTreeSet::new();
    rows.into_iter()
        .filter(|row| {
            if stated.insert(row.id.clone()) {
                return true;
            }
            losses.push(crate::loss::CreoLossCode::SurfaceRowRepeated.note(format!(
                "surface row {} in {} at offset {} restates the id of an earlier row; the first row stands and this copy is not stated",
                row.id, row.source_section, row.offset
            )));
            false
        })
        .collect()
}

pub(super) fn emit_geometry_arenas(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    brep_diagnostics: &BrepTransferDiagnostics,
    source_carriers: &mut super::super::source_carriers::SourceUnitCarriers,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    let mut surface_rows = surface_row_records(scan, &scan.surfaces.rows, "visibgeom");
    for plane in &scan.planes.datum_boundary_planes {
        surface_rows.extend(surface_row_records(
            scan,
            std::slice::from_ref(&plane.row),
            "actdatums",
        ));
    }
    let surface_rows = first_surface_rows(surface_rows, &mut losses);
    let nonvisible_surface_rows = first_surface_rows(
        surface_row_records(scan, &scan.surfaces.nonvisible_rows, "novisgeom"),
        &mut losses,
    );
    let cross_section_surface_rows = first_surface_rows(
        surface_row_records(
            scan,
            &scan.surfaces.cross_section_rows,
            "cross_section_geometry",
        ),
        &mut losses,
    );
    if ctx.depth() < DecodeDepth::Design {
        return Ok(losses);
    }
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::SurfaceRows,
            records: &surface_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "surface_namespace_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleSurfaceRows,
            records: &nonvisible_surface_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_surface_namespace_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CrossSectionSurfaceRows,
            records: &cross_section_surface_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "cross_section_surface_namespace_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let surface_contours = surface_contour_records(scan, &scan.surfaces.contours, "visibgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::SurfaceContours,
            records: &surface_contours,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "surface_contour_chain_entry",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_surface_contours =
        surface_contour_records(scan, &scan.surfaces.nonvisible_contours, "novisgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleSurfaceContours,
            records: &nonvisible_surface_contours,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_surface_contour_chain_entry",
            exactness: Exactness::ByteExact,
        },
    )?;
    let cross_section_surface_contours = surface_contour_records(
        scan,
        &scan.surfaces.cross_section_contours,
        "cross_section_geometry",
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CrossSectionSurfaceContours,
            records: &cross_section_surface_contours,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "cross_section_surface_contour_chain_entry",
            exactness: Exactness::ByteExact,
        },
    )?;
    let surface_prototypes =
        surface_prototype_records(scan, &scan.surfaces.prototype_records, "visibgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::SurfacePrototypes,
            records: &surface_prototypes,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "surface_prototype_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_surface_prototypes = surface_prototype_records(
        scan,
        &scan.surfaces.nonvisible_prototype_records,
        "novisgeom",
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleSurfacePrototypes,
            records: &nonvisible_surface_prototypes,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_surface_prototype_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    let tabulated_cylinder_curve_replays = tabulated_cylinder_curve_replay_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::TabulatedCylinderCurveReplays,
            records: &tabulated_cylinder_curve_replays,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "tabulated_cylinder_curve_replay",
            exactness: Exactness::ByteExact,
        },
    )?;
    let curve_parameters = curve_parameter_records(scan, &scan.curves.parameters, "visibgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CurveParameters,
            records: &curve_parameters,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "curve_parameter_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_curve_parameters =
        curve_parameter_records(scan, &scan.curves.nonvisible_parameters, "novisgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleCurveParameters,
            records: &nonvisible_curve_parameters,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_curve_parameter_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    let fc_curve_coordinates = fc_curve_coordinate_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FcCurveCoordinates,
            records: &fc_curve_coordinates,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "fc_curve_coordinates",
            exactness: Exactness::ByteExact,
        },
    )?;
    let fc05_circles = fc05_circle_records(scan);
    store_arena(ctx, token, ir, CreoArena::Fc05Circles, &fc05_circles)?;
    let fc05_cylinder_cap_pairs = fc05_cylinder_cap_pair_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::Fc05CylinderCapPairs,
        &fc05_cylinder_cap_pairs,
    )?;
    let prototype_pcurves = prototype_pcurve_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::PrototypePcurves,
        &prototype_pcurves,
    )?;
    let curve_prototype_topology = curve_prototype_topology_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::CurvePrototypeTopology,
        &curve_prototype_topology,
    )?;
    let curve_prototypes =
        curve_prototype_records(scan, &scan.curves.prototypes, "creo:curve:prototype");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CurvePrototypes,
            records: &curve_prototypes,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "curve_prototype",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_curve_prototypes = curve_prototype_records(
        scan,
        &scan.curves.nonvisible_prototypes,
        "creo:novisgeom:curve_prototype",
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleCurvePrototypes,
            records: &nonvisible_curve_prototypes,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_curve_prototype",
            exactness: Exactness::ByteExact,
        },
    )?;
    let cross_section_curve_prototypes = curve_prototype_records(
        scan,
        &scan.curves.cross_section_prototypes,
        "creo:cross_section_geometry:curve_prototype",
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CrossSectionCurvePrototypes,
            records: &cross_section_curve_prototypes,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "cross_section_curve_prototype",
            exactness: Exactness::ByteExact,
        },
    )?;
    let curve_topology_rows =
        curve_topology_row_records(scan, &scan.curves.topology_rows, "visibgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CurveTopologyRows,
            records: &curve_topology_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "curve_topology_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_curve_topology_rows =
        curve_topology_row_records(scan, &scan.curves.nonvisible_topology_rows, "novisgeom");
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleCurveTopologyRows,
            records: &nonvisible_curve_topology_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "nonvisible_curve_topology_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let cross_section_curve_rows = cross_section_curve_row_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CrossSectionCurveRows,
            records: &cross_section_curve_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "cross_section_curve_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let loop_array_frames = loop_array_frame_records(scan)?;
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::LoopArrayFrames,
        &loop_array_frames,
    )?;
    let loop_array_records = loop_array_record_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::LoopArrayRecords,
            records: &loop_array_records,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "loop_array_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    let half_edges = half_edge_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::HalfEdges,
            records: &half_edges,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "native_half_edge",
            exactness: Exactness::Derived,
        },
    )?;
    let native_loops = loop_records(scan);
    store_arena(ctx, token, ir, CreoArena::Loops, &native_loops)?;
    let topological_vertices = topological_vertex_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::TopologicalVertices,
        &topological_vertices,
    )?;
    let half_edge_vertex_incidence = half_edge_vertex_incidence_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::HalfEdgeVertexIncidence,
        &half_edge_vertex_incidence,
    )?;
    let face_components = face_component_records(scan);
    store_arena(ctx, token, ir, CreoArena::FaceComponents, &face_components)?;
    let face_admission_rejections = brep_diagnostics.face_admission_rejection_records();
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::BrepFaceAdmissionRejections,
        &face_admission_rejections,
    )?;
    let mut surface_parameters = surface_parameter_records(
        scan,
        scan.surfaces.rows.as_slice(),
        scan.surfaces.parameters.iter(),
        "visibgeom",
        &mut losses,
    );
    surface_parameters.extend(surface_parameter_records(
        scan,
        scan.planes
            .datum_boundary_planes
            .iter()
            .map(|plane| &plane.row),
        scan.planes
            .datum_boundary_planes
            .iter()
            .map(|plane| &plane.parameter),
        "actdatums",
        &mut losses,
    ));
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::SurfaceParameters,
            records: &surface_parameters,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.body_offset),
            tag: "surface_parameter_frame",
            exactness: Exactness::ByteExact,
        },
    )?;
    let nonvisible_surface_parameters = surface_parameter_records(
        scan,
        scan.surfaces.nonvisible_rows.as_slice(),
        scan.surfaces.nonvisible_parameters.iter(),
        "novisgeom",
        &mut losses,
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::NonvisibleSurfaceParameters,
            records: &nonvisible_surface_parameters,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.body_offset),
            tag: "nonvisible_surface_parameter_frame",
            exactness: Exactness::ByteExact,
        },
    )?;
    let cross_section_surface_parameters = surface_parameter_records(
        scan,
        scan.surfaces.cross_section_rows.as_slice(),
        scan.surfaces.cross_section_parameters.iter(),
        "cross_section_geometry",
        &mut losses,
    );
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::CrossSectionSurfaceParameters,
            records: &cross_section_surface_parameters,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.body_offset),
            tag: "cross_section_surface_parameter_frame",
            exactness: Exactness::ByteExact,
        },
    )?;
    let mut plane_local_systems = plane_local_system_records(
        scan,
        &scan.planes.local_systems,
        "creo:surface:plane_local_system",
    );
    for plane in &scan.planes.datum_boundary_planes {
        if let Some(frame) = &plane.local_system {
            plane_local_systems.extend(plane_local_system_records(
                scan,
                std::slice::from_ref(frame),
                "creo:actdatums:plane_local_system",
            ));
        }
    }
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::PlaneLocalSystems,
        &plane_local_systems,
    )?;
    let cross_section_plane_local_systems = plane_local_system_records(
        scan,
        &scan.planes.cross_section_local_systems,
        "creo:cross_section_geometry:plane_local_system",
    );
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::CrossSectionPlaneLocalSystems,
        &cross_section_plane_local_systems,
    )?;
    let plane_envelopes =
        plane_envelope_records(scan, &scan.planes.envelopes, "creo:surface:plane_envelope");
    store_arena(ctx, token, ir, CreoArena::PlaneEnvelopes, &plane_envelopes)?;
    let cross_section_plane_envelopes = plane_envelope_records(
        scan,
        &scan.planes.cross_section_envelopes,
        "creo:cross_section_geometry:plane_envelope",
    );
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::CrossSectionPlaneEnvelopes,
        &cross_section_plane_envelopes,
    )?;
    let outline_planes =
        outline_plane_records(scan, &scan.planes.outlines, "creo:surface:outline_plane");
    store_arena(ctx, token, ir, CreoArena::OutlinePlanes, &outline_planes)?;
    let positional_frame_planes = outline_plane_records(
        scan,
        &scan.planes.positional_frames,
        "creo:surface:positional_frame_plane",
    );
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::PositionalFramePlanes,
        &positional_frame_planes,
    )?;
    let cross_section_outline_planes = outline_plane_records(
        scan,
        &scan.planes.cross_section_outlines,
        "creo:cross_section_geometry:outline_plane",
    );
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::CrossSectionOutlinePlanes,
        &cross_section_outline_planes,
    )?;
    let datum_planes = datum_plane_records(scan);
    store_arena(ctx, token, ir, CreoArena::DatumPlanes, &datum_planes)?;
    let datum_cylinders = datum_cylinder_records(scan);
    store_arena(ctx, token, ir, CreoArena::DatumCylinders, &datum_cylinders)?;
    let feature_section_transforms = feature_section_transform_records(scan);
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::FeatureSectionTransforms,
        &feature_section_transforms,
    )?;
    let (feature_placement_instructions, missing_placement_definitions) =
        feature_placement_instruction_records(scan);
    push_unread_placement_instruction_losses(
        &feature_placement_instructions,
        &missing_placement_definitions,
        &mut losses,
    );
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::FeaturePlacementInstructions,
        &feature_placement_instructions,
    )?;
    let pcurve_endpoints = pcurve_endpoint_records(scan);
    for (record, offset) in &pcurve_endpoints {
        annotate(
            annotations,
            super::super::native::native_key(&record.id)?,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(*offset),
            "pcurve_endpoint_frames",
            Exactness::Derived,
        )?;
    }
    let mut pcurve_endpoint_payload = Vec::new();
    pcurve_endpoint_payload.extend(pcurve_endpoints.iter().map(|(record, _)| record));
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::PcurveEndpoints,
        &pcurve_endpoint_payload,
    )?;
    let feature_definitions = feature_definition_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureDefinitions,
            records: &feature_definitions,
            id: |definition| &definition.id,
            stream: |definition| definition.source_section,
            offset: |definition| cadmpeg_core::decode::u64_from_index(definition.offset),
            tag: "feature_definition_record",
            exactness: Exactness::ByteExact,
        },
    )?;
    for definition in &feature_definitions {
        let id = super::super::native::native_key(&definition.id)?;
        for field in [
            "sketch_segment_count",
            "dimension_count",
            "section_profiles",
        ] {
            annotations.field_exactness(&id, field, Exactness::Derived)?;
        }
    }
    let feature_entities = feature_entity_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureEntities,
            records: &feature_entities,
            id: |entity| &entity.id,
            stream: |_| "AllFeatur",
            offset: |entity| cadmpeg_core::decode::u64_from_index(entity.offset),
            tag: "feature_entity",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_entity_references = feature_entity_reference_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureEntityReferences,
            records: &feature_entity_references,
            id: |reference| &reference.id,
            stream: |_| "AllFeatur",
            offset: |reference| cadmpeg_core::decode::u64_from_index(reference.offset),
            tag: "feature_entity_reference",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_entity_tables = feature_entity_table_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureEntityTables,
            records: &feature_entity_tables,
            id: |table| &table.id,
            stream: |_| "AllFeatur",
            offset: |table| cadmpeg_core::decode::u64_from_index(table.offset),
            tag: "feature_entity_table",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_surface_replays = feature_surface_replay_associations(scan)?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureSurfaceReplays,
            records: &feature_surface_replays,
            id: |association| &association.id,
            stream: |_| "AllFeatur",
            offset: |association| cadmpeg_core::decode::u64_from_index(association.table_offset),
            tag: "feature_surface_replay_association",
            exactness: Exactness::Derived,
        },
    )?;
    let feature_geometry_tables = feature_geometry_table_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureGeometryTables,
            records: &feature_geometry_tables,
            id: |table| &table.id,
            stream: |table| table.source_section,
            offset: |table| cadmpeg_core::decode::u64_from_index(table.offset),
            tag: "feature_geometry_table",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_loop_history_entries = feature_loop_history_entry_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureLoopHistoryEntries,
            records: &feature_loop_history_entries,
            id: |entry| &entry.id,
            stream: |entry| entry.source_section,
            offset: |entry| cadmpeg_core::decode::u64_from_index(entry.offset),
            tag: "feature_loop_history_entry",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_affected_ids = feature_affected_id_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureAffectedIds,
            records: &feature_affected_ids,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_affected_ids",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_replay_affected_ids = feature_replay_affected_id_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureReplayAffectedIds,
            records: &feature_replay_affected_ids,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_replay_affected_ids",
            exactness: Exactness::ByteExact,
        },
    )?;
    let surface_merge_replay_affected_ids = surface_merge_replay_affected_id_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::SurfaceMergeReplayAffectedIds,
            records: &surface_merge_replay_affected_ids,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "surface_merge_replay_affected_ids",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_loop_restore_directions = feature_loop_restore_direction_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureLoopRestoreDirections,
            records: &feature_loop_restore_directions,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_loop_restore_direction",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_revolution_extents = feature_revolution_extent_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureRevolutionExtents,
            records: &feature_revolution_extents,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_revolution_extent",
            exactness: Exactness::Derived,
        },
    )?;
    let feature_rows = feature_row_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureRows,
            records: &feature_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let depdb_recipe_rows = depdb_recipe_row_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::DepdbRecipeRows,
            records: &depdb_recipe_rows,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "depdb_recipe_row",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_choices = feature_choice_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureChoices,
            records: &feature_choices,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_choice",
            exactness: Exactness::ByteExact,
        },
    )?;
    let feature_choice_fields = feature_choice_field_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureChoiceFields,
            records: &feature_choice_fields,
            id: |record| &record.id,
            stream: |record| record.source_section,
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_choice_field",
            exactness: Exactness::ByteExact,
        },
    )?;
    let sketches = sketch_records(ctx, scan, source_carriers)?;
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::Sketches,
            records: &sketches,
            id: |sketch| &sketch.id,
            stream: |sketch| &sketch.source_section,
            offset: |sketch| cadmpeg_core::decode::u64_from_index(sketch.offset),
            tag: "feature_sketch",
            exactness: Exactness::Derived,
        },
    )?;
    let curve_expressions = curve_expression_records(scan);
    for (expression, source) in curve_expressions.iter().zip(&scan.curves.expressions) {
        let source_section = source_section_ref(scan, source.expression_offset);
        annotate(
            annotations,
            super::super::native::native_key(&expression.id)?,
            source_section,
            cadmpeg_core::decode::u64_from_index(source.expression_offset),
            "curve_expression_program",
            Exactness::ByteExact,
        )?;
        annotations.field_exactness(
            super::super::native::native_key(&expression.id)?,
            "entity_type",
            Exactness::Derived,
        )?;
    }
    store_arena(
        ctx,
        token,
        ir,
        CreoArena::CurveExpressions,
        &curve_expressions,
    )?;
    let feature_operation_states = feature_operation_state_records(scan)?;
    emit_arena(
        ctx,
        token,
        ir,
        annotations,
        CreoArena::FeatureOperationStates,
        &feature_operation_states,
        |annotations, state| {
            let section = scan
                .framing
                .sections
                .iter()
                .find(|section| section.contains(state.offset))
                .map_or("MdlStatus", |section| section.name());
            annotate(
                annotations,
                super::super::native::native_key(&state.id)?,
                section,
                cadmpeg_core::decode::u64_from_index(state.offset),
                "feature_operation_state",
                Exactness::ByteExact,
            )?;
            Ok(())
        },
    )?;
    let feature_reference_names = feature_reference_name_records(scan);
    emit_uniform(
        ctx,
        token,
        ir,
        annotations,
        &UniformArena {
            key: CreoArena::FeatureReferenceNames,
            records: &feature_reference_names,
            id: |record| &record.id,
            stream: |_| "MdlRefInfo",
            offset: |record| cadmpeg_core::decode::u64_from_index(record.offset),
            tag: "feature_reference_name",
            exactness: Exactness::ByteExact,
        },
    )?;
    if let Some(family_table) = family_table_record(scan) {
        annotate(
            annotations,
            super::super::native::native_key(super::super::records::CreoFamilyTableRecord::ID)?,
            "FamilyInf",
            cadmpeg_core::decode::u64_from_index(family_table.offset),
            "configuration_driver_table_pointer",
            Exactness::ByteExact,
        )?;
        store_arena(ctx, token, ir, CreoArena::Configuration, &[family_table])?;
    }
    Ok(losses)
}

fn push_unread_placement_instruction_losses(
    records: &[super::super::records::CreoFeaturePlacementInstructionRecord<'_>],
    missing_definitions: &[String],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let unread: Vec<String> = records
        .iter()
        .filter(|record| {
            matches!(
                record.offset_value,
                crate::feature::definitions::PlacementInstructionOffset::Unread
            )
        })
        .map(|record| record.id.clone())
        .collect();
    losses.extend(
        crate::loss::CreoLossCode::FeatureConstructionIncomplete.notes_naming(
            "Feature placement instructions whose scalar offset could not be decoded",
            &unread,
        ),
    );
    losses.extend(
        crate::loss::CreoLossCode::FeatureConstructionIncomplete.notes_naming(
            "Feature definitions with fewer decoded placement instructions than declared",
            missing_definitions,
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::{emit_geometry_arenas, push_unread_placement_instruction_losses};
    use crate::decode::records::placement_instruction_test_record;
    use crate::decode::source_carriers::SourceUnitCarriers;
    use crate::decode::surfaces::brep::BrepTransferDiagnostics;
    use crate::loss::CreoLossCode;
    use cadmpeg_ir::codec::Codec;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::AnnotationBuilder;

    #[test]
    fn unread_placement_instruction_offset_charges_feature_construction_incomplete() {
        let mut stray = vec![0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff];
        stray.extend_from_slice(b"place_instruction_ptrs\0\xf8\x00\xf7\x42\xfb\xe2");
        stray.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8,
        ]);
        let mut stray_def = crate::test_support::blank_definition(42, Some(42));
        stray_def.body = stray;
        let stray_scan = crate::feature::definitions::placement_instruction_scan(&stray_def);
        let stray_records: Vec<_> = stray_scan
            .instructions
            .iter()
            .map(|row| {
                placement_instruction_test_record(
                    &format!("creo:featdefs:placement_instruction#42:{}", row.offset),
                    row.offset_value,
                )
            })
            .collect();
        let mut stray_losses = Vec::new();
        push_unread_placement_instruction_losses(&stray_records, &[], &mut stray_losses);
        assert!(stray_scan.instructions.is_empty());
        assert_eq!(stray_scan.missing_rows, 0);
        assert!(stray_losses.is_empty());

        let mut truncated = b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2".to_vec();
        truncated.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8,
        ]);
        let mut truncated_def = crate::test_support::blank_definition(42, Some(42));
        truncated_def.body = truncated;
        let truncated_scan =
            crate::feature::definitions::placement_instruction_scan(&truncated_def);
        assert!(truncated_scan.instructions.is_empty());
        assert_eq!(truncated_scan.missing_rows, 1);
        let missing = [format!(
            "creo:featdefs:definition#42 ({} missing)",
            truncated_scan.missing_rows
        )];
        let mut missing_losses = Vec::new();
        push_unread_placement_instruction_losses(&[], &missing, &mut missing_losses);
        assert_eq!(missing_losses.len(), 1);
        assert_eq!(
            missing_losses[0].code,
            CreoLossCode::FeatureConstructionIncomplete.kind()
        );
        assert!(missing_losses[0]
            .message
            .contains("creo:featdefs:definition#42"));

        let mut real = b"place_instruction_ptrs\0\xf8\x01\xf7\x42\xfb\xe2".to_vec();
        real.extend_from_slice(&[
            0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xed, 1, 2, 3, 4, 5, 6, 7, 8, 0xf6,
            0xf6, 0x05, 0xf6, 0x00, 0x00,
        ]);
        let mut real_def = crate::test_support::blank_definition(42, Some(42));
        real_def.body = real;
        let real_scan = crate::feature::definitions::placement_instruction_scan(&real_def);
        let records: Vec<_> = real_scan
            .instructions
            .iter()
            .map(|row| {
                placement_instruction_test_record(
                    &format!("creo:featdefs:placement_instruction#42:{}", row.offset),
                    row.offset_value,
                )
            })
            .collect();
        let mut losses = Vec::new();
        push_unread_placement_instruction_losses(&records, &[], &mut losses);
        assert_eq!(real_scan.missing_rows, 0);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            CreoLossCode::FeatureConstructionIncomplete.kind()
        );
        assert!(losses[0].message.contains(&records[0].id));
    }

    fn boundary_plane(
        surface_id: u32,
        offset: usize,
    ) -> crate::datum::boundary_planes::BoundaryPlane {
        crate::datum::boundary_planes::BoundaryPlane {
            row: crate::test_support::surface_row(
                surface_id,
                crate::surface::SurfaceKind::Plane,
                1,
                offset,
            ),
            parameter: crate::surface::SurfaceParameterRecord {
                surface_id,
                body: Vec::new(),
                scalar_tokens: Vec::new(),
                opaque_spans: Vec::new(),
                scalar_frames: Vec::new(),
                carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                    crate::surface::SurfaceKind::Plane,
                ),
                boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
                type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
                offset,
                body_offset: offset,
            },
            local_system: None,
            admitted: false,
        }
    }

    #[test]
    fn duplicate_datum_boundary_plane_surface_ids_emit_losses_without_colliding() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.planes.datum_boundary_planes = vec![boundary_plane(7, 10), boundary_plane(7, 20)];
        let classification = crate::dialect::classify(&scan).expect("classify");
        let token = crate::CreoCodec.native_token();
        let (losses, ir) = crate::decode::with_service_context(|ctx| {
            let (meta, _, _) =
                super::super::meta::source_meta(ctx, &scan, &classification, &mut Vec::new())
                    .expect("source meta");
            let mut ir = CadIr::decoded(meta);
            let mut annotations = AnnotationBuilder::new();
            let mut source_carriers = SourceUnitCarriers::new(None);
            let losses = emit_geometry_arenas(
                ctx,
                token,
                &scan,
                &mut ir,
                &mut annotations,
                &BrepTransferDiagnostics::default(),
                &mut source_carriers,
            )
            .expect("emit geometry arenas");
            (losses, ir)
        });
        let parameters = ir
            .native
            .own(token)
            .and_then(|ns| ns.arenas().get("surface_parameters"));
        assert!(
            parameters.is_none_or(Vec::is_empty),
            "expected no colliding surface_parameter records, got {parameters:?}"
        );
        // 1 loss from first_surface_rows + 2 losses from surface_parameter_records
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == CreoLossCode::SurfaceRowRepeated.kind())
                .count(),
            3,
            "{losses:?}"
        );
    }
}
