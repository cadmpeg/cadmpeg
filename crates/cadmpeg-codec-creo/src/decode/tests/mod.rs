// SPDX-License-Identifier: Apache-2.0
//! Decode-owner resolved-sketch and related unit tests.

use crate::decode::section::relation::SectionRelation;
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::geometry::{
    saved_section_missing_line_geometry, section_segment_geometry,
};
use crate::decode::sketch::radii::{
    section_axis_line_carrier_with_points, section_segment_intersection_carrier_with_missing_line,
};
use crate::decode::sketch_transfer::skamp_constraints::section_skamp_constraints_for_geometry;
use crate::decode::sweep::nurbs::extruded_geometry_surface;
use crate::decode::sweep::surfaces::placed_section_geometry_curve;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
use std::collections::BTreeMap;

mod admission;
mod blind_circular;
mod carrier_solver;
mod circular_profile;
mod coaxial_cones;
mod equation_constraints;
mod generated_nurbs;
mod generated_nurbs_extent;
mod generated_source;
mod interpolation_spline;
mod numbered_intersect;
mod nurbs_intersection;
mod resolved;
mod saved_line;
mod schema;
mod section_solver_constraints_require_complete_unique_semantics;
mod sketch_curve;
mod transfer_coverage;
mod zero_orientation;

pub(super) fn synchronize_skamp_count(
    definition: &mut crate::feature::definitions::FeatureDefinition,
) {
    let relations = definition.relations.as_mut().expect("relations");
    let count = u32::try_from(relations.skamps().len()).expect("skamp count");
    relations
        .skamps
        .as_mut()
        .expect("skamp table")
        .header_mut()
        .expect("skamp header")
        .declared_count = count;
}

pub(super) fn declared_solver_rows<T>(
    table: &mut Option<crate::feature::definitions::SolverSubtable<T>>,
) -> &mut Vec<T> {
    match table {
        Some(crate::feature::definitions::SolverSubtable::Declared { rows, .. }) => rows,
        _ => panic!("fixture requires a declared solver table"),
    }
}

fn synchronize_segment_count(definition: &mut crate::feature::definitions::FeatureDefinition) {
    let segments = definition.segments.as_mut().expect("segments");
    segments.declared_count =
        u32::try_from(segments.rows.ordinary().count()).expect("segment count");
}

fn parameter_slot(value: f64) -> crate::surface::SurfaceParameterScalar {
    crate::surface::SurfaceParameterScalar {
        value: Some(value),
        raw: vec![0].into(),
        offset: 0,
    }
}

fn simple_drilled_recipe_table(feature_id: u32) -> crate::feature::entity::FeatureEntityTable {
    let entries = vec![
        table_entry(21, 204, None),
        table_entry(22, 203, None),
        table_entry(19, 200, None),
        table_entry(11, 200, Some(1)),
        table_entry(13, 200, Some(2)),
        table_entry(15, 200, Some(3)),
        table_entry(17, 200, Some(4)),
        table_entry(23, 204, None),
        table_entry(24, 203, None),
        table_entry(12, 200, Some(1)),
        table_entry(14, 200, Some(2)),
        table_entry(16, 200, Some(3)),
        table_entry(18, 200, Some(4)),
        table_entry(31, 204, None),
        table_entry(32, 203, None),
        table_entry(33, 200, Some(1)),
        table_entry(34, 200, Some(2)),
        table_entry(35, 200, Some(3)),
        table_entry(36, 200, Some(4)),
    ];
    crate::feature::entity::FeatureEntityTable::new(
        feature_id,
        29,
        entries,
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([11, 12, 13, 14])
}

fn simple_drilled_recipe_surface_rows(feature_id: u32) -> Vec<crate::surface::SurfaceRow> {
    vec![
        surface_row(11, crate::surface::SurfaceKind::Cone, feature_id, 0),
        surface_row(12, crate::surface::SurfaceKind::Cone, feature_id, 0),
        surface_row(13, crate::surface::SurfaceKind::Cylinder, feature_id, 0),
        surface_row(14, crate::surface::SurfaceKind::Cylinder, feature_id, 0),
    ]
}

#[cfg(test)]
fn section_axis_line_carrier(
    definition: &crate::feature::definitions::FeatureDefinition,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    let variable_points = definition.variables.as_ref()?.reconciled_points().points;
    section_axis_line_carrier_with_points(&variable_points, segment)
}

#[cfg(test)]
fn section_segment_intersection_carrier(
    definition: &crate::feature::definitions::FeatureDefinition,
    radii: &BTreeMap<u32, f64>,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SectionGeometry> {
    let missing_line = saved_section_missing_line_geometry(definition);
    let variable_points = definition
        .variables
        .as_ref()
        .map(|variables| variables.reconciled_points().points)
        .unwrap_or_default();
    section_segment_intersection_carrier_with_missing_line(
        definition,
        radii,
        points,
        segment,
        missing_line.as_ref(),
        &variable_points,
    )
}

#[cfg(test)]
fn extruded_segment_surface(
    transform: &crate::placement::FeatureSectionTransform,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<SurfaceGeometry> {
    extruded_geometry_surface(transform, &section_segment_geometry(points, segment)?)
}

#[cfg(test)]
fn placed_section_curve_geometry(
    transform: &crate::placement::FeatureSectionTransform,
    points: &BTreeMap<u32, [f64; 2]>,
    segment: &crate::feature::definitions::FeatureSegment,
) -> Option<CurveGeometry> {
    placed_section_geometry_curve(transform, &section_segment_geometry(points, segment)?)
}

#[cfg(test)]
fn section_skamp_constraints(
    definition: &crate::feature::definitions::FeatureDefinition,
    sketch: &SketchId,
) -> Vec<(SectionRelation, usize)> {
    crate::decode::with_service_context(|ctx| {
        section_skamp_constraints_for_geometry(ctx, definition, sketch, None)
    })
    .expect("test section solve")
}

pub(in crate::decode) fn service_feature_plane_equations(
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Option<Vec<([f64; 3], [f64; 3])>> {
    crate::decode::sweep::planes::feature_plane_equations(scan, ir, source_carriers, feature_id)
        .map(|planes| {
            planes
                .into_iter()
                .map(|plane| (plane.origin, plane.normal))
                .collect::<Vec<_>>()
        })
}

pub(super) fn opaque(external_id: u32) -> crate::feature::definitions::FeatureOpaqueSegment {
    crate::feature::definitions::FeatureOpaqueSegment {
        kind: 25,
        directions: [None; 3],
        point_ids: [None; 2],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: usize::try_from(external_id).expect("fixture index fits usize"),
    }
}
