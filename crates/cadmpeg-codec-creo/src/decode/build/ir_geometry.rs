// SPDX-License-Identifier: Apache-2.0
//! Scanned analytic, sketch, and B-rep transfer plus coverage counters.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::BTreeSet;

use crate::container::ContainerScan;
use crate::feature::definitions::SolverSubtable;
use crate::loss::CreoLossCode;
use crate::surface::revolution::complete_rows;

use super::super::coverage::{
    curve_transfer_coverage, design_constraint_transfer_coverage, surface_transfer_coverage,
};
use super::super::feature_history::dimensions::{
    feature_relation_table_expected_rows, feature_relation_table_missing_rows,
};
use super::super::feature_history::revolution::{
    transfer_resolved_extrusion_vertex_orbit_curves, transfer_resolved_revolution_surfaces,
    transfer_resolved_revolution_vertex_orbit_curves,
};
use super::super::surfaces::brep::{
    transfer_native_brep, BrepTransferDiagnostics, NativeBrepInputs, NativeBrepTransferSummary,
};
use super::super::surfaces::cylinders::{
    report_point_outline_cylinders, report_unresolved_round_carriers,
    transfer_active_datum_cylinders, transfer_circular_sweep_cylinders,
    transfer_constrained_slot_fillet_cylinders, transfer_cross_section_planes,
    transfer_hole_cylinders, transfer_positional_cones, transfer_positional_cylinders,
    transfer_split_outline_cylinders,
};
use super::super::surfaces::fc05::transfer_fc05_cap_cylinders;
use super::super::surfaces::fillet::transfer_fillet_surfaces;
use super::super::surfaces::positional::{
    transfer_paired_envelope_spheres, transfer_positional_line_extrusion_planes,
    transfer_positional_ruled_arc_z_surfaces, transfer_positional_tori,
    transfer_tabulated_cylinder_dum_array_prototypes,
    transfer_tabulated_cylinder_spline_extrusions,
};
use super::super::surfaces::prototypes::{
    transfer_first_instance_prototype_surfaces, transfer_legacy_ascii_surface_carriers,
    transfer_positional_spline_replays,
};
use super::super::surfaces::tab_cyl_rows::transfer_tab_cyl_control_point_rows;
use super::super::surfaces::transfer_curves::{
    transfer_carrier_intersection_curves, transfer_nurbs_boundary_curves,
};
use super::super::surfaces::transfer_part_product;
use super::super::sweep::extent::report_extent_conflicts;
use super::super::sweep::extrusion_brep::transfer_resolved_extrusion_breps;
use super::super::sweep::revolution_brep::transfer_resolved_revolution_breps;
use super::super::sweep::surfaces::{
    transfer_feature_extrusion_surfaces, transfer_saved_spline_curves,
};
use crate::decode::analytic::carriers::{
    periodic_twin_partners, report_non_visible_carriers, retain_unresolved_surface_carriers,
    transfer_topology_bound_cylinders, transfer_topology_bound_planes, PlacedCarrierState,
};
use crate::decode::analytic::pcurves::{transfer_analytic_pcurve_carriers, NamedSurfaces};
use crate::decode::sketch_transfer::transfer::transfer_sketches;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};

fn append_borrowed_curve_ids<'a>(
    target: &mut BTreeSet<CurveId>,
    source: impl IntoIterator<Item = &'a CurveId>,
) {
    for id in source {
        if target.contains(id) {
            continue;
        }
        target.insert(id.clone());
    }
}

// resource-cap: MAX_TOPOLOGY_CARRIER_ROUNDS = 4
const MAX_TOPOLOGY_CARRIER_ROUNDS: usize = 8;

pub(super) fn transfer_and_record_scanned_geometry(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    coverage: &mut cadmpeg_ir::report::decode::Coverage,
    transfer_losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<BrepTransferDiagnostics, CodecError> {
    let cross_section_plane_count =
        transfer_cross_section_planes(ctx, scan, ir, annotations, source_carriers)?;
    let first_instance_prototype_surface_count = transfer_first_instance_prototype_surfaces(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    super::super::sweep::surfaces::transfer_envelope_replay_surfaces(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let positional_spline_replay_count = transfer_positional_spline_replays(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let legacy_ascii_surface_carrier_count = transfer_legacy_ascii_surface_carriers(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let legacy_torus_sphere_carrier_count = scan
        .surfaces
        .legacy_carriers
        .iter()
        .filter(|carrier| {
            matches!(
                carrier.geometry,
                crate::legacy_geometry::LegacySurfaceGeometry::Torus { .. }
                    | crate::legacy_geometry::LegacySurfaceGeometry::Sphere { .. }
            )
        })
        .count();
    let paired_envelope_sphere_count =
        transfer_paired_envelope_spheres(ctx, scan, ir, annotations, source_carriers)?;
    let positional_torus_count =
        transfer_positional_tori(ctx, scan, ir, annotations, source_carriers)?;
    let positional_line_extrusion_plane_count =
        transfer_positional_line_extrusion_planes(ctx, scan, ir, annotations, source_carriers)?;
    let _positional_ruled_arc_z_surface_count =
        transfer_positional_ruled_arc_z_surfaces(ctx, scan, ir, annotations, source_carriers)?;
    let tabulated_cylinder_spline_extrusion_count = transfer_tabulated_cylinder_spline_extrusions(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?
    .checked_add(transfer_tabulated_cylinder_dum_array_prototypes(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?)
    .ok_or_else(|| CodecError::malformed("tabulated cylinder surface count overflows"))?
    .checked_add(transfer_tab_cyl_control_point_rows(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?)
    .ok_or_else(|| CodecError::malformed("tabulated cylinder surface count overflows"))?;
    let _fillet_surface_count =
        transfer_fillet_surfaces(ctx, scan, ir, annotations, source_carriers)?;
    transfer_fc05_cap_cylinders(ctx, scan, ir, annotations, transfer_losses, source_carriers)?;
    let saved_spline_curve_count =
        transfer_saved_spline_curves(ctx, scan, ir, annotations, transfer_losses, source_carriers)?;
    let sketch_segment_coverage =
        transfer_sketches(ctx, scan, ir, annotations, transfer_losses, source_carriers)?;
    let feature_revolution_surface_count = transfer_resolved_revolution_surfaces(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let feature_revolution_vertex_orbit_curve_count =
        transfer_resolved_revolution_vertex_orbit_curves(
            ctx,
            scan,
            ir,
            annotations,
            source_carriers,
        )?;
    let feature_extrusion_surface_count = transfer_feature_extrusion_surfaces(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let feature_extrusion_vertex_orbit_curve_count =
        transfer_resolved_extrusion_vertex_orbit_curves(
            ctx,
            scan,
            ir,
            annotations,
            source_carriers,
        )?;
    super::super::sweep::revolution_carriers::transfer_active_boundary_planes(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let active_datum_cylinder_count = transfer_active_datum_cylinders(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let circular_sweep_cylinder_count =
        transfer_circular_sweep_cylinders(ctx, scan, ir, annotations, source_carriers)?;
    let positional_cylinders = transfer_positional_cylinders(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let positional_cone_count =
        transfer_positional_cones(ctx, scan, ir, annotations, source_carriers)?;
    let parameters = &scan.surfaces.parameters;
    let unique_parameters =
        crate::uniqueness::UniqueById::new(parameters, |record| record.surface_id);
    transfer_losses.extend(
        parameters
            .iter()
            .filter(|record| {
                complete_rows::extent_assumed(record)
                    && unique_parameters.get(record.surface_id).is_some()
            })
            .map(|record| complete_rows::extent_assumed_note(record.surface_id, record.offset)),
    );
    let _periodic_twin_surface_count = transfer_periodic_twin_surfaces(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let split_outline_cylinder_count =
        transfer_split_outline_cylinders(ctx, scan, ir, annotations, source_carriers)?;
    let hole_cylinder_count = transfer_hole_cylinders(ctx, scan, ir, annotations, source_carriers)?;
    let constrained_slot_fillet_cylinder_count =
        transfer_constrained_slot_fillet_cylinders(ctx, scan, ir, annotations, source_carriers)?;
    let analytic_pcurve_carriers = transfer_analytic_pcurve_carriers(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    super::super::sweep::surfaces::transfer_sampled_sweep_circles(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let analytic_pcurve_carrier_count = analytic_pcurve_carriers.len();
    let nurbs_boundary_curves = transfer_nurbs_boundary_curves(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let extrusion_plane_boundary_curve_count = nurbs_boundary_curves.extrusion_plane_count;
    let extrusion_plane_section_generator_curve_count =
        nurbs_boundary_curves.extrusion_plane_section_generator_count;
    let shared_extrusion_generator_curve_count =
        nurbs_boundary_curves.shared_extrusion_generator_count;
    let carrier_state = PlacedCarrierState::new(scan)?;
    let mut derived_intersection_curves = transfer_carrier_intersection_curves(
        ctx,
        scan,
        ir,
        annotations,
        &nurbs_boundary_curves.endpoint_witnesses,
        &carrier_state,
        source_carriers,
    )?;
    append_borrowed_curve_ids(&mut derived_intersection_curves, &nurbs_boundary_curves.ids);
    let mut topology_bound_plane_count = 0_usize;
    let mut topology_bound_cylinder_count = 0_usize;
    for _ in 0..MAX_TOPOLOGY_CARRIER_ROUNDS {
        let (round_planes, cached_solve) = transfer_topology_bound_planes(
            ctx,
            scan,
            ir,
            annotations,
            &nurbs_boundary_curves.endpoint_witnesses,
            &carrier_state,
            source_carriers,
        )?;
        let round_cylinders = transfer_topology_bound_cylinders(
            ctx,
            scan,
            ir,
            annotations,
            match cached_solve {
                Some(cached) => {
                    super::super::analytic::carriers::TopologicalVertexSource::Cached(cached)
                }
                None => super::super::analytic::carriers::TopologicalVertexSource::Solve {
                    carrier_state: &carrier_state,
                    nurbs_endpoint_witnesses: &nurbs_boundary_curves.endpoint_witnesses,
                },
            },
            source_carriers,
        )?;
        let curves_before = ir.geometry.curves.len();
        let round_intersections = transfer_carrier_intersection_curves(
            ctx,
            scan,
            ir,
            annotations,
            &nurbs_boundary_curves.endpoint_witnesses,
            &carrier_state,
            source_carriers,
        )?;
        let new_curves = ir
            .geometry
            .curves
            .len()
            .checked_sub(curves_before)
            .ok_or_else(|| CodecError::malformed("curve count shrank during carrier round"))?;
        derived_intersection_curves.extend(round_intersections);
        topology_bound_plane_count = topology_bound_plane_count
            .checked_add(round_planes)
            .ok_or_else(|| CodecError::malformed("topology-bound plane count overflows"))?;
        topology_bound_cylinder_count = topology_bound_cylinder_count
            .checked_add(round_cylinders)
            .ok_or_else(|| CodecError::malformed("topology-bound cylinder count overflows"))?;
        if (round_planes == 0 && round_cylinders == 0) || new_curves == 0 {
            break;
        }
    }
    append_borrowed_curve_ids(&mut derived_intersection_curves, &analytic_pcurve_carriers);
    crate::decode::analytic::pcurves::settle_admitted_sampled_pcurve_losses(
        ctx,
        scan,
        ir,
        transfer_losses,
        source_carriers,
    )?;
    let NativeBrepTransferSummary {
        topological_point_count,
        native_topological_edge_count,
        diagnostics,
    } = transfer_native_brep(
        ctx,
        scan,
        ir,
        annotations,
        NativeBrepInputs {
            carriers: &carrier_state,
            derived_intersections: &derived_intersection_curves,
            nurbs_endpoints: &nurbs_boundary_curves.endpoint_witnesses,
        },
        transfer_losses,
        source_carriers,
    )?;
    diagnostics.record_coverage(coverage);
    let mut brep_diagnostics = diagnostics;
    let feature_revolution_brep_count = transfer_resolved_revolution_breps(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    report_extent_conflicts(scan, ir, source_carriers, transfer_losses)?;
    let feature_extrusion_brep_count = transfer_resolved_extrusion_breps(
        ctx,
        scan,
        ir,
        annotations,
        &mut brep_diagnostics,
        source_carriers,
    )?;
    retain_unresolved_surface_carriers(ctx, scan, ir, annotations, source_carriers)?;
    report_non_visible_carriers(ir, transfer_losses);
    report_point_outline_cylinders(scan, ir, transfer_losses, source_carriers)?;
    let transferred_part_product = transfer_part_product(ctx, scan, ir, annotations)?;
    report_unresolved_round_carriers(scan, source_carriers, transfer_losses)?;
    super::super::assembly::transfer_assembly_members(
        ctx,
        scan,
        ir,
        annotations,
        transfer_losses,
        source_carriers,
    )?;
    let decoded_feature_skamp_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .map(|relations| relations.skamps().len())
        .sum::<usize>();
    let missing_feature_skamp_row_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .map(|relations| {
            relations
                .skamps
                .as_ref()
                .map_or(0, SolverSubtable::missing_rows)
        })
        .sum::<usize>();
    let relations = || {
        source_carriers
            .sections()
            .iter()
            .flat_map(|section| &section.relations)
    };
    let skamp_constraint_coverage =
        design_constraint_transfer_coverage(relations(), ":skamp:", "creo:skamp:");
    let decoded_feature_relation_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .map(|relations| relations.rows.len())
        .sum::<usize>();
    let missing_feature_relation_row_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .try_fold(0usize, |missing, relations| {
            missing
                .checked_add(feature_relation_table_missing_rows(relations)?)
                .ok_or_else(|| CodecError::malformed("missing relation row count exceeds usize"))
        })?;
    let malformed_feature_relation_table_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .filter(|relations| feature_relation_table_expected_rows(relations).is_none())
        .count();
    let decoded_feature_relation_triple_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .map(|relations| relations.triples().len())
        .sum::<usize>();
    let missing_feature_relation_triple_row_count = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.relations.as_ref())
        .map(|relations| {
            relations
                .triples
                .as_ref()
                .map_or(0, SolverSubtable::missing_rows)
        })
        .sum::<usize>();
    let relation_constraint_coverage =
        design_constraint_transfer_coverage(relations(), ":relation:", "creo:relation:");
    let equation_constraint_coverage =
        design_constraint_transfer_coverage(relations(), ":equation:", "creo:equation:");
    let surface_coverage = surface_transfer_coverage(
        &scan.surfaces.rows,
        &ir.geometry.surfaces,
        &ir.geometry.procedural_surfaces,
    )?;
    let surface_rows_by_id = crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let surface_params_by_id =
        crate::uniqueness::UniqueById::new(&scan.surfaces.parameters, |r| r.surface_id);
    let decoded_type24_round_edge_envelope_count = scan
        .surfaces
        .parameters
        .iter()
        .filter_map(|record| {
            surface_rows_by_id
                .get(record.surface_id)
                .filter(|row| row.kind == crate::surface::SurfaceKind::Cylinder)?;
            (surface_params_by_id.get(record.surface_id) == Some(record)).then_some(())?;
            record.type24_round_edge_envelope()
        })
        .count();
    let curve_coverage = curve_transfer_coverage(&scan.curves.topology_rows, &ir.geometry.curves)?;
    for (code, text, names) in [
        (
            CreoLossCode::VisibGeomSurfaceUntransferred,
            "Unique VisibGeom surface rows were not transferred as carriers and remain structural \
             namespace records",
            &surface_coverage.names.untransferred(),
        ),
        (
            CreoLossCode::VisibGeomSurfaceAmbiguous,
            "VisibGeom surface ids that several rows use were not resolved to a single carrier",
            &surface_coverage.names.ambiguous,
        ),
        (
            CreoLossCode::VisibGeomCurveUntransferred,
            "Unique VisibGeom curve-topology rows were not transferred as carriers and remain \
             structural namespace records",
            &curve_coverage.names.untransferred(),
        ),
        (
            CreoLossCode::VisibGeomCurveAmbiguous,
            "VisibGeom curve-topology ids that several rows use were not resolved to a single \
             carrier",
            &curve_coverage.names.ambiguous,
        ),
        (
            CreoLossCode::SectionIncidenceNative,
            "Active section incidence constraints of these sketches retain native operands because \
             their neutral semantics or referenced geometry remain unresolved",
            &skamp_constraint_coverage.active_native_names(),
        ),
        (
            CreoLossCode::SectionRelationNative,
            "Active section dimension relations of these sketches retain native operands because \
             their neutral semantics, incidence join, or referenced geometry remain unresolved",
            &relation_constraint_coverage.active_native_names(),
        ),
    ] {
        transfer_losses.extend(code.notes_naming(text, names));
    }
    {
        coverage.record(
            crate::coverage::UNIQUE_VISIBLE_SURFACE_ROW_COUNT,
            surface_coverage.unique_rows(),
        );
        coverage.record(
            crate::coverage::TRANSFERRED_VISIBLE_SURFACE_ROW_COUNT,
            surface_coverage.transferred_rows(),
        );
        coverage.record(
            crate::coverage::RETAINED_UNKNOWN_VISIBLE_SURFACE_ROW_COUNT,
            surface_coverage.retained_unknown_rows(),
        );
        coverage.record(
            crate::coverage::UNTRANSFERRED_VISIBLE_SURFACE_ROW_COUNT,
            surface_coverage
                .unique_rows()
                .checked_sub(surface_coverage.transferred_rows())
                .ok_or_else(|| {
                    CodecError::malformed("transferred geometry count exceeds source count")
                })?,
        );
        coverage.record(
            crate::coverage::AMBIGUOUS_VISIBLE_SURFACE_ROW_COUNT,
            surface_coverage.ambiguous_rows(),
        );
        for kind in crate::decode::coverage::SURFACE_KINDS {
            let (rows, transferred) = surface_coverage.family(kind);
            let unknown = surface_coverage.unknown_family(kind);
            if kind == crate::surface::SurfaceKind::Revolution
                && rows == 0
                && transferred == 0
                && unknown == 0
            {
                continue;
            }
            let keys = crate::coverage::surface_family_keys(kind);
            coverage.record(keys.visible, rows);
            coverage.record(keys.transferred, transferred);
            coverage.record(
                keys.untransferred,
                rows.checked_sub(transferred).ok_or_else(|| {
                    CodecError::malformed("transferred geometry count exceeds source count")
                })?,
            );
            coverage.record(keys.retained_unknown, unknown);
        }
        coverage.record(
            crate::coverage::UNIQUE_VISIBLE_CURVE_ROW_COUNT,
            curve_coverage.unique_rows(),
        );
        coverage.record(
            crate::coverage::TRANSFERRED_VISIBLE_CURVE_ROW_COUNT,
            curve_coverage.transferred_rows(),
        );
        coverage.record(
            crate::coverage::RETAINED_UNKNOWN_VISIBLE_CURVE_ROW_COUNT,
            curve_coverage.retained_unknown_rows(),
        );
        coverage.record(
            crate::coverage::UNTRANSFERRED_VISIBLE_CURVE_ROW_COUNT,
            curve_coverage
                .unique_rows()
                .checked_sub(curve_coverage.transferred_rows())
                .ok_or_else(|| {
                    CodecError::malformed("transferred geometry count exceeds source count")
                })?,
        );
        coverage.record(
            crate::coverage::AMBIGUOUS_VISIBLE_CURVE_ROW_COUNT,
            curve_coverage.ambiguous_rows(),
        );
        for (type_byte, (rows, transferred)) in curve_coverage.by_type() {
            coverage.record_hex_byte(
                crate::coverage::VISIBLE_CURVE_TYPE_ROW_COUNT,
                *type_byte,
                *rows,
            );
            coverage.record_hex_byte(
                crate::coverage::TRANSFERRED_VISIBLE_CURVE_TYPE_ROW_COUNT,
                *type_byte,
                *transferred,
            );
            coverage.record_hex_byte(
                crate::coverage::RETAINED_UNKNOWN_VISIBLE_CURVE_TYPE_ROW_COUNT,
                *type_byte,
                curve_coverage
                    .unknown_by_type()
                    .get(type_byte)
                    .copied()
                    .unwrap_or_default(),
            );
        }
        coverage.record(
            crate::coverage::TRANSFERRED_CROSS_SECTION_PLANE_COUNT,
            cross_section_plane_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FIRST_INSTANCE_PROTOTYPE_SURFACE_COUNT,
            first_instance_prototype_surface_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_POSITIONAL_SPLINE_REPLAY_COUNT,
            positional_spline_replay_count,
        );
        if legacy_ascii_surface_carrier_count != 0 {
            coverage.record(
                crate::coverage::TRANSFERRED_LEGACY_ASCII_SURFACE_CARRIER_COUNT,
                legacy_ascii_surface_carrier_count,
            );
        }
        if legacy_torus_sphere_carrier_count != 0 {
            coverage.record(
                crate::coverage::DECODED_LEGACY_TORUS_OR_SPHERE_CARRIER_COUNT,
                legacy_torus_sphere_carrier_count,
            );
        }
        coverage.record(
            crate::coverage::TRANSFERRED_PAIRED_ENVELOPE_SPHERE_COUNT,
            paired_envelope_sphere_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_POSITIONAL_TORUS_COUNT,
            positional_torus_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_POSITIONAL_LINE_EXTRUSION_PLANE_COUNT,
            positional_line_extrusion_plane_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TABULATED_CYLINDER_SPLINE_EXTRUSION_COUNT,
            tabulated_cylinder_spline_extrusion_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_SAVED_SPLINE_CURVE_COUNT,
            saved_spline_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TOPOLOGICAL_POINT_COUNT,
            topological_point_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_NATIVE_TOPOLOGICAL_EDGE_COUNT,
            native_topological_edge_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_ANALYTIC_PCURVE_CARRIER_COUNT,
            analytic_pcurve_carrier_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_EXTRUSION_PLANE_BOUNDARY_CURVE_COUNT,
            extrusion_plane_boundary_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_EXTRUSION_PLANE_SECTION_GENERATOR_CURVE_COUNT,
            extrusion_plane_section_generator_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_SHARED_EXTRUSION_GENERATOR_CURVE_COUNT,
            shared_extrusion_generator_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TOPOLOGY_BOUND_PLANE_SURFACE_COUNT,
            topology_bound_plane_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TOPOLOGY_BOUND_CYLINDER_SURFACE_COUNT,
            topology_bound_cylinder_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_REVOLUTION_SURFACE_COUNT,
            feature_revolution_surface_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_REVOLUTION_VERTEX_ORBIT_CURVE_COUNT,
            feature_revolution_vertex_orbit_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_EXTRUSION_SURFACE_COUNT,
            feature_extrusion_surface_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_EXTRUSION_VERTEX_ORBIT_CURVE_COUNT,
            feature_extrusion_vertex_orbit_curve_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_CIRCULAR_SWEEP_CYLINDER_COUNT,
            circular_sweep_cylinder_count,
        );
        if active_datum_cylinder_count != 0 {
            coverage.record(
                crate::coverage::TRANSFERRED_ACTIVE_DATUM_CYLINDER_COUNT,
                active_datum_cylinder_count,
            );
        }
        coverage.record(
            crate::coverage::TRANSFERRED_HOLE_CYLINDER_COUNT,
            hole_cylinder_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_POSITIONAL_CYLINDER_COUNT,
            positional_cylinders.transferred,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_COMPLETE_ENVELOPE_COUNT,
            positional_cylinders.round_edge_complete_envelopes,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_MISSING_SUPPORT_PLANE_COUNT,
            positional_cylinders.round_edge_missing_support_planes,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_UNSOLVED_CARRIER_COUNT,
            positional_cylinders.round_edge_unsolved_carriers,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_SOLVED_CARRIER_COUNT,
            positional_cylinders.round_edge_solved_carriers,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_ROUND_EDGE_CARRIER_COUNT,
            positional_cylinders.round_edge_transferred_carriers,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_NO_PERPENDICULAR_SUPPORT_PAIR_COUNT,
            positional_cylinders.round_edge_no_perpendicular_support_pair,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_ENDPOINT_INCIDENCE_MISMATCH_COUNT,
            positional_cylinders.round_edge_endpoint_incidence_mismatch,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_RADIUS_PROJECTION_MISMATCH_COUNT,
            positional_cylinders.round_edge_radius_projection_mismatch,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_NONUNIQUE_RADIUS_COUNT,
            positional_cylinders.round_edge_nonunique_radius,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_CARRIER_VALIDATION_FAILURE_COUNT,
            positional_cylinders.round_edge_carrier_validation_failure,
        );
        coverage.record(
            crate::coverage::ROUND_EDGE_REPLAY_CONFLICT_COUNT,
            positional_cylinders.round_edge_replay_conflict,
        );
        coverage.record(
            crate::coverage::AXIAL_INTERVAL_CORNER_ENVELOPE_COUNT,
            positional_cylinders.axial_interval_corner_envelopes,
        );
        coverage.record(
            crate::coverage::AXIAL_INTERVAL_CORNER_SOLVED_CARRIER_COUNT,
            positional_cylinders.axial_interval_corner_solved_carriers,
        );
        coverage.record(
            crate::coverage::DECODED_TYPE24_ROUND_EDGE_ENVELOPE_COUNT,
            decoded_type24_round_edge_envelope_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_POSITIONAL_CONE_COUNT,
            positional_cone_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_SPLIT_OUTLINE_CYLINDER_COUNT,
            split_outline_cylinder_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_CONSTRAINED_SLOT_FILLET_CYLINDER_COUNT,
            constrained_slot_fillet_cylinder_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_REVOLUTION_BREP_COUNT,
            feature_revolution_brep_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_EXTRUSION_BREP_COUNT,
            feature_extrusion_brep_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_PART_PRODUCT_COUNT,
            usize::from(transferred_part_product),
        );
        coverage.record(
            crate::coverage::DECODED_FEATURE_SEGMENT_ROW_COUNT,
            sketch_segment_coverage.decoded_rows(),
        );
        coverage.record(
            crate::coverage::RESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT,
            sketch_segment_coverage.resolved_geometry(),
        );
        coverage.record(
            crate::coverage::UNRESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT,
            sketch_segment_coverage
                .decoded_rows()
                .checked_sub(sketch_segment_coverage.resolved_geometry())
                .ok_or_else(|| {
                    CodecError::malformed("transferred geometry count exceeds source count")
                })?,
        );
        for (family, (decoded, resolved)) in sketch_segment_coverage.families() {
            let keys = crate::coverage::sketch_segment_keys(family);
            coverage.record(keys.decoded, decoded);
            coverage.record(keys.resolved, resolved);
            coverage.record(
                keys.unresolved,
                decoded.checked_sub(resolved).ok_or_else(|| {
                    CodecError::malformed("transferred geometry count exceeds source count")
                })?,
            );
        }
        coverage.record(
            crate::coverage::MISSING_FEATURE_SEGMENT_ROW_COUNT,
            sketch_segment_coverage.missing_rows(),
        );
        coverage.record(
            crate::coverage::DECODED_FEATURE_SKAMP_COUNT,
            decoded_feature_skamp_count,
        );
        coverage.record(
            crate::coverage::MISSING_FEATURE_SKAMP_ROW_COUNT,
            missing_feature_skamp_row_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.transferred,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_NATIVE_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.native,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TYPED_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.typed()?,
        );
        coverage.record(
            crate::coverage::ACTIVE_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.active,
        );
        coverage.record(
            crate::coverage::ACTIVE_NATIVE_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.active_native,
        );
        coverage.record(
            crate::coverage::ACTIVE_TYPED_FEATURE_SKAMP_CONSTRAINT_COUNT,
            skamp_constraint_coverage.active_typed()?,
        );
        for (kind, count) in &skamp_constraint_coverage.native_by_kind {
            coverage.record_indexed(
                crate::coverage::TRANSFERRED_NATIVE_FEATURE_SKAMP_TYPE_CONSTRAINT_COUNT,
                *kind,
                *count,
            );
        }
        for (kind, count) in &skamp_constraint_coverage.active_native_by_kind {
            coverage.record_indexed(
                crate::coverage::ACTIVE_NATIVE_FEATURE_SKAMP_TYPE_CONSTRAINT_COUNT,
                *kind,
                *count,
            );
        }
        coverage.record(
            crate::coverage::DECODED_FEATURE_RELATION_COUNT,
            decoded_feature_relation_count,
        );
        coverage.record(
            crate::coverage::MISSING_FEATURE_RELATION_ROW_COUNT,
            missing_feature_relation_row_count,
        );
        coverage.record(
            crate::coverage::MALFORMED_FEATURE_RELATION_TABLE_COUNT,
            malformed_feature_relation_table_count,
        );
        coverage.record(
            crate::coverage::DECODED_FEATURE_RELATION_TRIPLE_COUNT,
            decoded_feature_relation_triple_count,
        );
        coverage.record(
            crate::coverage::MISSING_FEATURE_RELATION_TRIPLE_ROW_COUNT,
            missing_feature_relation_triple_row_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.transferred,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_NATIVE_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.native,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_TYPED_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.typed()?,
        );
        coverage.record(
            crate::coverage::ACTIVE_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.active,
        );
        coverage.record(
            crate::coverage::ACTIVE_NATIVE_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.active_native,
        );
        coverage.record(
            crate::coverage::ACTIVE_TYPED_FEATURE_RELATION_CONSTRAINT_COUNT,
            relation_constraint_coverage.active_typed()?,
        );
        for (kind, count) in &relation_constraint_coverage.native_by_kind {
            coverage.record_indexed(
                crate::coverage::TRANSFERRED_NATIVE_FEATURE_RELATION_TYPE_CONSTRAINT_COUNT,
                *kind,
                *count,
            );
        }
        for (kind, count) in &relation_constraint_coverage.active_native_by_kind {
            coverage.record_indexed(
                crate::coverage::ACTIVE_NATIVE_FEATURE_RELATION_TYPE_CONSTRAINT_COUNT,
                *kind,
                *count,
            );
        }
        if equation_constraint_coverage.transferred != 0 {
            coverage.record(
                crate::coverage::TRANSFERRED_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.transferred,
            );
            coverage.record(
                crate::coverage::TRANSFERRED_NATIVE_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.native,
            );
            coverage.record(
                crate::coverage::TRANSFERRED_TYPED_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.typed()?,
            );
            coverage.record(
                crate::coverage::ACTIVE_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.active,
            );
            coverage.record(
                crate::coverage::ACTIVE_NATIVE_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.active_native,
            );
            coverage.record(
                crate::coverage::ACTIVE_TYPED_FEATURE_EQUATION_CONSTRAINT_COUNT,
                equation_constraint_coverage.active_typed()?,
            );
        }
    }
    Ok(brep_diagnostics)
}

fn transfer_periodic_twin_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    transfer_losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    let mut first_row_offsets = std::collections::BTreeMap::new();
    for row in &scan.surfaces.rows {
        first_row_offsets.entry(row.id).or_insert(row.offset);
    }
    let mut transferred = 0_usize;
    for (twin, partner) in periodic_twin_partners(scan) {
        let Some(&partner_offset) = first_row_offsets.get(&partner) else {
            continue;
        };
        let Some(geometry) = source_carriers
            .visible_surface(ir, partner)
            .and_then(NamedSurfaces::unique)
            .cloned()
        else {
            continue;
        };
        if !matches!(
            geometry,
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(_)
                    | cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cone(_)
                    | cadmpeg_ir::geometry::SolvedSurfaceGeometry::Torus(_)
                    | cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(_)
            )
        ) {
            continue;
        }
        let id = crate::identity::compose_checked::<cadmpeg_ir::ids::SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            twin,
        )?;
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id.clone(),
            geometry,
            CarrierRecord {
                section: "VisibGeom",
                offset: partner_offset,
                tag: "periodic_twin_face",
                object: format_args!("VisibGeom:{twin}"),
            },
        )? {
            continue;
        }
        transfer_losses.push(
            crate::loss::CreoLossCode::PeriodicTwinCarrierAssumed.note(format!(
                "Face {twin} takes its carrier, orientation and body owner from periodic seam partner face {partner}"
            )).with_entity(id.as_str()),
        );
        transferred = transferred
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("periodic twin surface count overflows"))?;
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests {
    use crate::test_support::{cylinder_geometry, model_surface, surface_row};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::AnnotationBuilder;

    use super::{transfer_and_record_scanned_geometry, transfer_periodic_twin_surfaces};

    #[test]
    fn intersections_revisit_carriers_proven_by_topology_bound_planes() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows = vec![
            crate::surface::SurfaceRow {
                id: 5,
                kind: crate::surface::SurfaceKind::Plane,
                feature_id: 1,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code01,
                next_surface: 0,
                offset: 10,
            },
            surface_row(6, crate::surface::SurfaceKind::Cylinder, 1, 11),
        ];
        scan.curves.topology_rows = vec![
            crate::curve::CurveTopologyRow {
                id: 10,
                type_byte: 0,
                feature_id: 1,
                directions: [0; 2],
                faces: [std::num::NonZeroU32::new(5), None],
                next_edges: [10, 0],
                offset: 20,
            },
            crate::curve::CurveTopologyRow {
                id: 12,
                type_byte: 0,
                feature_id: 1,
                directions: [0; 2],
                faces: [std::num::NonZeroU32::new(5), std::num::NonZeroU32::new(6)],
                next_edges: [12, 12],
                offset: 21,
            },
        ];
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            vec![crate::topology::HalfEdgeId {
                curve_id: 10,
                side: crate::topology::Side::Zero,
            }],
        ));

        let mut ir = CadIr::empty();
        ir.geometry.curves.push(Curve::new(
            CurveId::mint("creo:visibgeom:curve#10".to_string()).expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 4.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    5.0,
                )
                .expect("valid CircleCurve fixture"),
            )),
        ));
        ir.geometry.surfaces.push(model_surface(
            6,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0),
        ));

        let arena = DecodeArena::new();
        let bytes = [0_u8];
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("test decode context");
        let mut annotations = AnnotationBuilder::new();
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        transfer_and_record_scanned_geometry(
            &ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut coverage,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
        .expect("synthetic geometry transfer");

        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| {
                curve.id
                    == CurveId::mint("creo:visibgeom:curve#12".to_string())
                        .expect("identity grammar")
            })
            .expect("plane-cylinder intersection curve");
        let Some(SolvedCurveGeometry::Circle(circle_curve)) = curve.geometry.solved() else {
            panic!("expected exact plane-cylinder circle");
        };
        let center = circle_curve.center().get();
        let axis = circle_curve.frame().axis().as_raw();
        let radius = circle_curve.radius().get();
        assert_eq!(center, Point3::new(0.0, 0.0, 4.0));
        assert_eq!(*axis, Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(radius, 5.0);
        assert_eq!(
            coverage.get("transferred_topology_bound_plane_surface_count"),
            Some(&1)
        );
    }
    #[test]
    fn periodic_twin_surface_transfer_charges_an_assumed_carrier_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.push(surface_row(
            200,
            crate::surface::SurfaceKind::Cylinder,
            1,
            10,
        ));
        scan.curves
            .topology_rows
            .push(crate::curve::CurveTopologyRow {
                id: 10,
                type_byte: 1,
                feature_id: 1,
                directions: [1, 0xf6],
                faces: [
                    std::num::NonZeroU32::new(100),
                    std::num::NonZeroU32::new(200),
                ],
                next_edges: [0, 0],
                offset: 20,
            });
        scan.curves
            .two_chart_pcurves
            .push(crate::curve::TwoChartPcurveSamples {
                curve_id: 10,
                faces: [100, 200],
                samples: vec![[[0.5, 0.0], [0.5, 1.0]], [[0.5, 2.0], [0.5, 3.0]]],
                offset: 30,
            });
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(model_surface(
            200,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0),
        ));
        let arena = DecodeArena::new();
        let bytes = [0_u8];
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("test decode context");
        let mut annotations = AnnotationBuilder::new();
        let mut losses = Vec::new();
        let transferred = transfer_periodic_twin_surfaces(
            &ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
        .expect("synthetic twin transfer");
        assert_eq!(transferred, 1);
        assert!(ir
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id.as_str() == "creo:visibgeom:surface#100"));
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::CreoLossCode::PeriodicTwinCarrierAssumed.kind()
        );
    }

    #[test]
    fn intersections_iterate_until_chained_topology_bound_planes_settle() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows = vec![
            crate::surface::SurfaceRow {
                id: 5,
                kind: crate::surface::SurfaceKind::Plane,
                feature_id: 1,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code01,
                next_surface: 0,
                offset: 10,
            },
            surface_row(6, crate::surface::SurfaceKind::Cylinder, 1, 11),
            crate::surface::SurfaceRow {
                id: 7,
                kind: crate::surface::SurfaceKind::Plane,
                feature_id: 1,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code01,
                next_surface: 0,
                offset: 12,
            },
        ];
        // Curve 10 (circle on plane 5) proves plane 5 in round 1.
        // Curve 12 (on planes 5 & 6) is solved by round-1 intersection (circle on z=4).
        // Plane 7 only has loop edge 12, so plane 7 can only be proven in round 2!
        scan.curves.topology_rows = vec![
            crate::curve::CurveTopologyRow {
                id: 10,
                type_byte: 0,
                feature_id: 1,
                directions: [0; 2],
                faces: [std::num::NonZeroU32::new(5), None],
                next_edges: [10, 0],
                offset: 20,
            },
            crate::curve::CurveTopologyRow {
                id: 12,
                type_byte: 0,
                feature_id: 1,
                directions: [0; 2],
                faces: [std::num::NonZeroU32::new(5), std::num::NonZeroU32::new(6)],
                next_edges: [12, 12],
                offset: 21,
            },
        ];
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(5),
            vec![crate::topology::HalfEdgeId {
                curve_id: 10,
                side: crate::topology::Side::Zero,
            }],
        ));
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(7),
            vec![crate::topology::HalfEdgeId {
                curve_id: 12,
                side: crate::topology::Side::Zero,
            }],
        ));
        let mut ir = CadIr::empty();
        ir.geometry.curves.push(Curve::new(
            CurveId::mint("creo:visibgeom:curve#10".to_string()).expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 4.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    5.0,
                )
                .expect("circle"),
            )),
        ));
        ir.geometry.surfaces.push(model_surface(
            6,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 5.0),
        ));
        let arena = DecodeArena::new();
        let bytes = [0_u8];
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).expect("ctx");
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        transfer_and_record_scanned_geometry(
            &ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut coverage,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
        .expect("transfer");
        let plane_7 = ir.geometry.surfaces.iter().find(|surface| {
            surface.id.as_str() == "creo:visibgeom:surface#7"
                && matches!(
                    surface.geometry.solved(),
                    Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(_))
                )
        });
        assert!(
            plane_7.is_some(),
            "chained topology-bound plane 7 should be solved after round-1 intersection creates curve 12"
        );
    }
}
