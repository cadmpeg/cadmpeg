// SPDX-License-Identifier: Apache-2.0
//! Decode-owner resolved-sketch and related unit tests.

use crate::decode::sketch::geometry::section_segment_geometry;
use crate::decode::sweep::nurbs::extruded_geometry_surface;
use crate::decode::sweep::surfaces::placed_section_geometry_curve;
use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
use std::collections::BTreeMap;

mod admission;
mod blind_circular;
mod carrier_solver;
mod circular_profile;
mod coaxial_cones;
mod generated_nurbs;
mod generated_source;
mod interpolation_spline;
mod numbered_intersect;
mod nurbs_intersection;
mod resolved;
mod saved_line;
mod schema;
mod section_solver_constraints_require_complete_unique_semantics;
mod sketch_curve;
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

fn parameter_slot(value: f64) -> crate::surface::SurfaceParameterScalar {
    crate::surface::SurfaceParameterScalar {
        value: Some(value),
        raw: vec![0].into(),
        offset: 0,
    }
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

/// The radius a round feature holds constant, under a service context and default unit carriers.
#[track_caller]
pub(in crate::decode) fn service_constant_radius(
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    feature_id: u32,
) -> Option<f64> {
    crate::decode::with_service_context(|ctx| {
        crate::decode::feature_history::round::round_constant_radius(
            ctx,
            scan,
            ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            feature_id,
        )
    })
    .expect("round constant radius")
}

/// The operation a feature schema resolves to under a service context and default unit carriers.
#[track_caller]
pub(in crate::decode) fn service_schema_operation(
    scan: &crate::container::ContainerScan<'_>,
    ir: &cadmpeg_ir::document::CadIr,
    feature_id: u32,
    schema_class: Option<crate::feature::schema::SchemaClass>,
    kind: &str,
) -> crate::decode::operation::Operation {
    crate::decode::with_service_context(|ctx| {
        crate::decode::feature_history::draft::schema_operation(
            ctx,
            scan,
            ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            feature_id,
            schema_class,
            kind,
        )
    })
    .expect("valid test fixture")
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
