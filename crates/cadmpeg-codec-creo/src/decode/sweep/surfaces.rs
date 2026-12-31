// SPDX-License-Identifier: Apache-2.0
//! Section surface and curve construction and extrusion surface transfer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::feature_history::draft::feature_allows_linear_extrusion_with;
use super::super::feature_history::link::{
    analytic_surface_id_for_feature, generated_surface_id_for_feature, surface_kind_for_geometry,
};
use super::super::native::annotate;
use super::super::sketch::geometry::{
    resolved_section_segment_geometry, saved_section_entity_geometry,
};
use super::super::sketch::intersect::section_point_in_model;
use super::super::sketch::radii::trim_segment_id;
use super::super::sketch::skamp::section_segment_rows;
use super::super::uniqueness::{
    unique_feature_definition_for_transform, unique_section_transforms,
};
use super::extent::resolved_feature_extrusion_span;
use super::generator::{resolve_curve_generator, shared_generator, CylinderPatch};
use super::nurbs::{
    extruded_geometry_surface, extruded_nurbs_surface, placed_section_nurbs, saved_spline_nurbs,
    translated_nurbs_curve,
};
use crate::container::ContainerScan;
use crate::curve::{ChartPaths, TwoChartPcurveSamples};
use crate::decode::analytic::equations::CarrierEquation;
use crate::decode::analytic::pcurves::{
    linear_pcurve_carrier, unresolved_plane_chart_ids, ModelSurfaceIndex,
};
use crate::decode::analytic::stored_samples::{self, EPS_STORED_SAMPLE};
use crate::decode::operation::RevolutionAxis;
use crate::decode::sketch_transfer::identity::{
    ambiguous_section_segment_external_ids, saved_section_entities, saved_section_external_id,
    unique_saved_section_internal_ids,
};
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::decode::surfaces::intersection_resolve::curve_contains_points;
use crate::decode::surfaces::prototypes::unique_surface_prototype_associations;
use crate::loss::CreoLossCode;
use crate::scalar;
use crate::vecmath::{dot, normalize, normalize_with_length, points_agree_within};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::edge_range::{conic_angle, sampled_arc_runs_forward};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

const EPS_RADIUS_NONZERO: f64 = 1.0e-10;
const EPS_COPLANAR_RESIDUAL: f64 = 1.0e-9;
const EPS_RADIAL_SPEED: f64 = 1.0e-10;
const EPS_AXIAL_RATE: f64 = 1.0e-10;
const EPS_MAJOR_RADIUS: f64 = 1.0e-10;
use crate::decode::section::SectionGeometry;
use cadmpeg_ir::geometry::revolved::revolved_circle;
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::BTreeSet;

pub(in crate::decode) fn push_saved_spline_loss(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    spline: &crate::feature::definitions::FeatureSavedSpline,
    reason: impl std::fmt::Display,
) {
    let kind = crate::loss::CreoLossCode::SectionSplineUnresolved.kind();
    if losses
        .iter()
        .any(|loss| loss.code == kind && loss.is_about(spline.offset))
    {
        return;
    }
    losses.push(
        crate::loss::CreoLossCode::SectionSplineUnresolved
            .note(format!(
                "Saved section spline at offset {} {reason}",
                spline.offset
            ))
            .about(spline.offset),
    );
}

fn project_point_onto_axis(
    point: [f64; 3],
    axis_origin: [f64; 3],
    axis: [f64; 3],
) -> ([f64; 3], [f64; 3], f64, f64) {
    let displacement = std::array::from_fn(|index| point[index] - axis_origin[index]);
    let axial = dot(displacement, axis);
    let on_axis = std::array::from_fn(|index| axis_origin[index] + axial * axis[index]);
    let radial = std::array::from_fn(|index| point[index] - on_axis[index]);
    let radius = dot(radial, radial).sqrt();
    let scale = point
        .iter()
        .chain(&axis_origin)
        .map(|coordinate| coordinate.abs())
        .fold(1.0, f64::max);
    (on_axis, radial, radius, scale)
}

/// The curve of a saved spline. A spline that forms none is a loss.
fn saved_spline_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    spline: &crate::feature::definitions::FeatureSavedSpline,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<NurbsCurve>, cadmpeg_core::CodecError> {
    Ok(saved_spline_nurbs(ctx, spline)?
        .map_err(|reason| {
            push_saved_spline_loss(
                losses,
                spline,
                format_args!("cannot form a NURBS curve: {reason}"),
            );
        })
        .ok())
}

pub(in super::super) fn revolved_section_surface(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &SectionGeometry,
    revolution_axis: &RevolutionAxis,
) -> Option<SurfaceGeometry> {
    let axis = normalize([
        revolution_axis.direction.x,
        revolution_axis.direction.y,
        revolution_axis.direction.z,
    ])?;
    let axis_origin = [
        revolution_axis.origin.x,
        revolution_axis.origin.y,
        revolution_axis.origin.z,
    ];
    let point = |values: [f64; 3]| Point3::from(values);
    match geometry {
        SectionGeometry::Line { start, end } => {
            let start = section_point_in_model(transform, [start.u, start.v]);
            let end = section_point_in_model(transform, [end.u, end.v]);
            let direction = normalize(std::array::from_fn(|index| end[index] - start[index]))?;
            let (mut on_axis, mut radial, mut radius, mut scale) =
                project_point_onto_axis(start, axis_origin, axis);
            let mut min_radius = EPS_RADIUS_NONZERO * scale;
            if radius <= min_radius {
                (on_axis, radial, radius, scale) = project_point_onto_axis(end, axis_origin, axis);
                min_radius = EPS_RADIUS_NONZERO * scale;
            }
            let axial_rate = dot(direction, axis);
            let radial_rate =
                std::array::from_fn(|index| direction[index] - axial_rate * axis[index]);
            let radial_speed = dot(radial_rate, radial_rate).sqrt();
            if radius > min_radius {
                let coplanar_residual = dot(crate::vecmath::cross(radial, radial_rate), axis).abs();
                (coplanar_residual <= EPS_COPLANAR_RESIDUAL * radius).then_some(())?;
            }
            let reference = normalize(radial).or_else(|| normalize(radial_rate))?;
            if radial_speed <= EPS_RADIAL_SPEED {
                (radius > min_radius).then_some(())?;
                return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                        point(on_axis),
                        Vector3::from(axis),
                        Vector3::from(reference),
                        radius,
                    )
                    .ok()?,
                )));
            }
            if axial_rate.abs() <= EPS_AXIAL_RATE {
                return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        point(on_axis),
                        Vector3::from(axis),
                        Vector3::from(reference),
                    )
                    .ok()?,
                )));
            }
            let radial_rate = dot(radial_rate, reference);
            let cone_axis = if radial_rate / axial_rate < 0.0 {
                std::array::from_fn(|index| -axis[index])
            } else {
                axis
            };
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    point(on_axis),
                    Vector3::from(cone_axis),
                    Vector3::from(reference),
                    radius,
                    1.0,
                    radial_rate.abs().atan2(axial_rate.abs()),
                )
                .ok()?,
            )))
        }
        SectionGeometry::Arc { center, radius, .. }
        | SectionGeometry::Circle { center, radius } => {
            let center = section_point_in_model(transform, [center.u, center.v]);
            let axis = UnitVector3::new(Vector3::from(axis))?;
            let side = [transform.u_axis(), transform.v_axis()]
                .into_iter()
                .find_map(|side| axis.perpendicular_direction(Vector3::from(side)))?;
            revolved_circle(
                FinitePoint3::new(point(center))?,
                *radius,
                (point(axis_origin), axis),
                side,
                EPS_MAJOR_RADIUS,
            )
            .map(SurfaceGeometry::Solved)
        }
        _ => None,
    }
}

pub(in super::super) fn placed_section_geometry_curve(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &SectionGeometry,
) -> Option<CurveGeometry> {
    match geometry {
        SectionGeometry::Line { start, end } => {
            let start = section_point_in_model(transform, [start.u, start.v]);
            let end = section_point_in_model(transform, [end.u, end.v]);
            let direction = normalize(std::array::from_fn(|axis| end[axis] - start[axis]))?;
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::from(start),
                    Vector3::from(direction),
                )
                .ok()?,
            )))
        }
        SectionGeometry::ReferenceLine { origin, direction } => {
            let origin = section_point_in_model(transform, [origin.u, origin.v]);
            let direction = normalize([
                direction.u * transform.u_axis()[0] + direction.v * transform.v_axis()[0],
                direction.u * transform.u_axis()[1] + direction.v * transform.v_axis()[1],
                direction.u * transform.u_axis()[2] + direction.v * transform.v_axis()[2],
            ])?;
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::from(origin),
                    Vector3::from(direction),
                )
                .ok()?,
            )))
        }
        SectionGeometry::Arc { center, radius, .. }
        | SectionGeometry::Circle { center, radius } => {
            let center = section_point_in_model(transform, [center.u, center.v]);
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::from(center),
                    transform.normal_vector(),
                    transform.u_axis_vector(),
                    radius.get(),
                )
                .ok()?,
            )))
        }
        _ => None,
    }
}

fn unique_feature_surface_row(
    rows: &[crate::surface::SurfaceRow],
    surface_id: u32,
    feature_id: u32,
    expected_kind: crate::surface::SurfaceKind,
) -> bool {
    crate::surface::unique_surface_row(rows, surface_id)
        .is_some_and(|row| row.feature_id == feature_id && row.kind.same_family(expected_kind))
}

pub(in crate::decode) fn repeated_saved_spline_entity_ids(
    definition: &crate::feature::definitions::FeatureDefinition,
) -> BTreeSet<u32> {
    cadmpeg_core::decode::repeated_keys(saved_section_entities(definition).filter_map(|entity| {
        match entity {
            crate::feature::definitions::FeatureSavedEntity::Spline(spline) => spline.entity_id,
            _ => None,
        }
    }))
}

pub(in crate::decode) fn saved_spline_curve_id(
    counts: &std::collections::BTreeMap<u32, usize>,
    definition: &crate::feature::definitions::FeatureDefinition,
    spline: &crate::feature::definitions::FeatureSavedSpline,
    repeated_entity_ids: &BTreeSet<u32>,
) -> Result<(CurveId, String), cadmpeg_core::CodecError> {
    let suffix = match spline.entity_id {
        Some(entity_id) if !repeated_entity_ids.contains(&entity_id) => format!("{entity_id}"),
        _ => format!("offset{}", spline.offset),
    };
    let def_scope = crate::decode::sketch_ids::definition_scoped_id(counts, definition, "");
    let def_scope = def_scope.strip_prefix('#').unwrap_or(&def_scope);
    let curve_id = crate::identity::compose_checked::<CurveId>(
        &crate::identity::FEATDEFS_SAVED_SPLINE_CURVE,
        format_args!("{def_scope}:{suffix}"),
    )?;
    Ok((curve_id, suffix))
}

pub(in super::super) fn transfer_saved_spline_curves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let counts = crate::decode::sketch_ids::definition_id_counts(scan);
    let mut transferred = 0_usize;
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            continue;
        };
        let repeated = repeated_saved_spline_entity_ids(definition);
        for spline in saved_section_entities(definition).filter_map(|entity| match entity {
            crate::feature::definitions::FeatureSavedEntity::Spline(spline) => Some(spline),
            _ => None,
        }) {
            let Some(nurbs) = saved_spline_curve(ctx, spline, losses)? else {
                continue;
            };
            let (curve_id, suffix) = saved_spline_curve_id(&counts, definition, spline, &repeated)?;
            let Some(placed) = placed_section_nurbs(transform, &nurbs) else {
                push_saved_spline_loss(
                    losses,
                    spline,
                    "has a pole with no finite place in the model.",
                );
                continue;
            };
            transferred = transferred
                .checked_add(usize::from(source_carriers.admit_row_curve(
                    ctx,
                    ir,
                    annotations,
                    curve_id,
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(placed)),
                    CarrierRecord {
                        section: "FeatDefs",
                        offset: spline.offset,
                        tag: "placed_saved_interpolation_spline",
                        object: format_args!("FeatDefs:saved_spline#{suffix}"),
                    },
                )?))
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "saved spline curve transfer count overflow",
                    )
                })?;
        }
    }
    Ok(transferred)
}

pub(in super::super) fn revolved_nurbs_surface(
    directrix: &NurbsCurve,
    axis: &RevolutionAxis,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Option<NurbsSurface> {
    let (direction, _) =
        normalize_with_length([axis.direction.x, axis.direction.y, axis.direction.z])?;
    let turn = [0.0, std::f64::consts::TAU];
    let turn = RationalArc::circular(turn, turn)?;
    NurbsSurface::revolved(directrix, axis.origin.get(), direction, turn, false)
        .map_err(|error| {
            refusal.note(
                format_args!("creo revolved NURBS surface record for {record}"),
                &error,
            );
        })
        .ok()
}

pub(in super::super) struct RevolvedSectionCircle {
    center: Point3,
    axis: Vector3,
    ref_direction: Vector3,
    radius: f64,
}

impl RevolvedSectionCircle {
    pub(super) fn leaves_along(&self, direction: Vector3) -> bool {
        self.axis.cross(self.ref_direction).dot(direction) > 0.0
    }
}

impl TryFrom<RevolvedSectionCircle> for CurveGeometry {
    type Error = &'static str;

    fn try_from(circle: RevolvedSectionCircle) -> Result<Self, Self::Error> {
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            circle.center,
            circle.axis,
            circle.ref_direction,
            circle.radius,
        )
        .map(|curve| Self::Solved(SolvedCurveGeometry::Circle(curve)))
    }
}

pub(in super::super) fn revolved_section_circle(
    transform: &crate::placement::FeatureSectionTransform,
    point: [f64; 2],
    axis: &RevolutionAxis,
) -> Option<RevolvedSectionCircle> {
    let axis_direction = normalize([axis.direction.x, axis.direction.y, axis.direction.z])?;
    let axis_origin = [axis.origin.x, axis.origin.y, axis.origin.z];
    let point = section_point_in_model(transform, point);
    let (center, radial, radius, scale) =
        project_point_onto_axis(point, axis_origin, axis_direction);
    (radius > EPS_RADIUS_NONZERO * scale).then_some(())?;
    let reference = radial.map(|component| component / radius);
    Some(RevolvedSectionCircle {
        center: Point3::from(center),
        axis: Vector3::from(axis_direction),
        ref_direction: Vector3::from(reference),
        radius,
    })
}

pub(in super::super) fn extruded_section_line(
    transform: &crate::placement::FeatureSectionTransform,
    point: [f64; 2],
) -> Option<CurveGeometry> {
    let direction = transform.normal();
    let origin = section_point_in_model(transform, point);
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::from(origin),
            Vector3::from(direction),
        )
        .ok()?,
    )))
}

pub(in super::super) fn transfer_feature_extrusion_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let schema_classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let resolved_sections = source_carriers.resolved_sections();
    let mut transferred = 0_usize;
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            continue;
        };
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        if !feature_allows_linear_extrusion_with(scan, &schema_classes, feature_id) {
            continue;
        }
        let Some(order_table) = &definition.order_table else {
            continue;
        };
        let unique_saved_ids = unique_saved_section_internal_ids(definition);
        let ambiguous_segment_ids = ambiguous_section_segment_external_ids(definition);
        let points = crate::decode::source_carriers::resolved_points_in_cache(
            resolved_sections.as_deref(),
            ctx,
            definition,
        )?;
        let solved: BTreeSet<u32> = definition
            .trim_entities
            .iter()
            .flat_map(|trim_entities| &trim_entities.rows)
            .filter_map(|row| trim_segment_id(definition, row))
            .collect();
        let segments = definition
            .segments
            .as_ref()
            .filter(|table| table.is_complete())
            .map(|_| section_segment_rows(definition))
            .unwrap_or_default();
        let mut admit_section_carrier = |surface_id: u32,
                                         geometry: SurfaceGeometry,
                                         offset: usize,
                                         tag: &'static str|
         -> Result<usize, cadmpeg_core::CodecError> {
            let id = crate::identity::compose_checked::<SurfaceId>(
                &crate::identity::VISIBGEOM_SURFACE,
                surface_id,
            )?;
            Ok(usize::from(source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: "FeatDefs",
                    offset,
                    tag,
                    object: format_args!("VisibGeom:{surface_id}"),
                },
            )?))
        };
        for segment in segments
            .iter()
            .filter(|segment| solved.contains(&segment.external_id))
        {
            let Some(section_geometry) =
                resolved_section_segment_geometry(definition, &points, segment)
            else {
                continue;
            };
            let Some(geometry) = extruded_geometry_surface(transform, &section_geometry) else {
                continue;
            };
            let Some(surface_id) = analytic_surface_id_for_feature(
                &scan.surfaces.rows,
                &scan.features.entity_tables,
                feature_id,
                segment.external_id,
                &geometry,
            ) else {
                continue;
            };
            transferred = transferred
                .checked_add(admit_section_carrier(
                    surface_id,
                    geometry,
                    segment.offset,
                    "protextrude_section_carrier",
                )?)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("extrusion surface transfer count overflow")
                })?;
        }

        for (internal_id, section_geometry, offset) in
            saved_section_entities(definition).filter_map(saved_section_entity_geometry)
        {
            let Some(external_id) = saved_section_external_id(
                order_table,
                &unique_saved_ids,
                &ambiguous_segment_ids,
                internal_id,
            ) else {
                continue;
            };
            let Some(native_surface_id) = generated_surface_id_for_feature(
                &scan.features.entity_tables,
                feature_id,
                external_id,
            ) else {
                continue;
            };
            let Some(geometry) = extruded_geometry_surface(transform, &section_geometry) else {
                continue;
            };
            let Some(expected_kind) = surface_kind_for_geometry(&geometry) else {
                continue;
            };
            if !unique_feature_surface_row(
                &scan.surfaces.rows,
                native_surface_id,
                feature_id,
                expected_kind,
            ) {
                continue;
            }
            transferred = transferred
                .checked_add(admit_section_carrier(
                    native_surface_id,
                    geometry,
                    offset,
                    "protextrude_saved_section_carrier",
                )?)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "saved extrusion surface transfer count overflow",
                    )
                })?;
        }

        let splines = saved_section_entities(definition)
            .filter_map(|entity| match entity {
                crate::feature::definitions::FeatureSavedEntity::Spline(spline) => Some(spline),
                _ => None,
            })
            .filter_map(|spline| {
                let internal_id = spline.entity_id?;
                let external_id = saved_section_external_id(
                    order_table,
                    &unique_saved_ids,
                    &ambiguous_segment_ids,
                    internal_id,
                )?;
                let surface_id = generated_surface_id_for_feature(
                    &scan.features.entity_tables,
                    feature_id,
                    external_id,
                )?;
                unique_feature_surface_row(
                    &scan.surfaces.rows,
                    surface_id,
                    feature_id,
                    crate::surface::SurfaceKind::Extrusion(
                        crate::surface::ExtrusionVariant::Linear,
                    ),
                )
                .then_some((surface_id, internal_id, spline))
            });
        let Some(span) =
            resolved_feature_extrusion_span(scan, ir, source_carriers, definition, transform)?
        else {
            continue;
        };
        let lower_translation = transform.normal().map(|value| value * span.lower());
        let sweep = transform
            .normal()
            .map(|value| value * (span.upper() - span.lower()));
        for (native_surface_id, internal_id, spline) in splines {
            let Some(section_curve) = saved_spline_curve(ctx, spline, losses)? else {
                continue;
            };
            let Some(directrix) = placed_section_nurbs(transform, &section_curve)
                .and_then(|placed| translated_nurbs_curve(&placed, lower_translation))
            else {
                push_saved_spline_loss(
                    losses,
                    spline,
                    format_args!(
                        "is a directrix of feature {feature_id} with a pole that has no finite \
                         place in the model."
                    ),
                );
                continue;
            };
            let mut refusal = crate::lane_refusal::LaneRefusals::new();
            let Some(surface) = extruded_nurbs_surface(
                &directrix,
                sweep,
                &format_args!(
                    "surface {native_surface_id} from saved-spline entity {internal_id} at offset {}",
                    spline.offset
                ),
                &mut refusal,
            )
            else {
                for record in refusal.take_records() {
                    push_saved_spline_loss(
                        losses,
                        spline,
                        format_args!("forms no extruded surface carrier: {record}"),
                    );
                }
                continue;
            };
            let surface_id = crate::identity::compose_checked::<SurfaceId>(
                &crate::identity::VISIBGEOM_SURFACE,
                native_surface_id,
            )?;
            if source_carriers.holds_surface(&surface_id)
                || ir.geometry.surfaces.iter().any(|s| s.id == surface_id)
            {
                continue;
            }
            let Some((lower_knot, upper_knot)) = directrix
                .knots()
                .first()
                .zip(directrix.knots().last())
                .map(|(lower, upper)| (*lower, *upper))
            else {
                push_saved_spline_loss(
                    losses,
                    spline,
                    format_args!("is a directrix of feature {feature_id} with no knot range."),
                );
                continue;
            };
            if !source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
                CarrierRecord {
                    section: "FeatDefs",
                    offset: spline.offset,
                    tag: "protextrude_spline_surface",
                    object: format_args!("VisibGeom:{native_surface_id}"),
                },
            )? {
                continue;
            }
            let curve_id: CurveId = super::feature_brep_identity(
                &crate::identity::FEATURE_EXTRUSION_DIRECTRIX,
                feature_id,
                internal_id,
            )?;
            source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
                CarrierRecord {
                    section: "FeatDefs",
                    offset: spline.offset,
                    tag: "protextrude_spline_directrix",
                    object: format_args!("FeatDefs:saved_spline#{internal_id}"),
                },
            )?;
            let procedural_id: ProceduralSurfaceId = super::feature_brep_identity(
                &crate::identity::FEATURE_EXTRUSION_CONSTRUCTION,
                feature_id,
                internal_id,
            )?;
            annotate(
                annotations,
                &procedural_id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(spline.offset),
                "protextrude_spline_surface_construction",
                Exactness::Derived,
            )?;
            source_carriers.admit_procedural(
                ir,
                &surface_id,
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                    curve_id,
                    Some([lower_knot, upper_knot]),
                    Vector3::from(sweep),
                    None,
                    None,
                )
                .map(|admitted_payload| {
                    ProceduralSurface::new(
                        procedural_id,
                        ProceduralSurfaceDefinition::Extrusion(admitted_payload),
                        None,
                    )
                })
                .map_err(cadmpeg_core::CodecError::malformed)?,
            )?;
            transferred = transferred.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "spline extrusion surface transfer count overflow",
                )
            })?;
        }
    }
    Ok(transferred)
}

const EPS_ENVELOPE_AGREEMENT: f64 = 1.0e-9;

fn envelope(body: &[u8]) -> Option<[f64; 10]> {
    let cache = scalar::ScalarCache::default();
    let mut values = [0.0; 10];
    let mut slot = 0usize;
    let mut cursor = 0;
    let mut previous = None;
    let mut angular = false;
    while cursor < body.len() {
        let token = *body.get(cursor)?;
        angular |= token != 0x12 && scalar::sweep::angle(token).is_some();
        let (value, repeat, end) = scalar::sweep::run(body, cursor, previous, &cache)?;
        value.is_finite().then_some(())?;
        let next = slot.checked_add(repeat)?;
        values.get_mut(slot..next)?.fill(value);
        slot = next;
        cursor = end;
        previous = Some(value);
    }
    (angular && slot == values.len()).then_some(values)
}

fn axis_permutation(geometry: &SurfaceGeometry) -> bool {
    let (axis, reference) = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(surface)) => (
            *surface.frame().axis().as_raw(),
            *surface.frame().reference().as_raw(),
        ),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(surface))
            if surface.major_radius().get() > surface.minor_radius().get().abs() =>
        {
            (
                *surface.frame().axis().as_raw(),
                *surface.frame().reference().as_raw(),
            )
        }
        _ => return false,
    };
    [axis, reference].into_iter().all(|direction| {
        [direction.x, direction.y, direction.z]
            .into_iter()
            .filter(|value| value.abs() == 1.0)
            .count()
            == 1
            && [direction.x, direction.y, direction.z]
                .into_iter()
                .all(|value| matches!(value, -1.0 | 0.0 | 1.0))
    })
}

fn parameters(bounds: [f64; 2], angular: bool) -> Option<Vec<f64>> {
    let [start, end] = bounds;
    (start <= end).then_some(())?;
    let mut result = vec![start, end];
    if angular {
        (end - start <= std::f64::consts::TAU).then_some(())?;
        for angle in [
            -std::f64::consts::TAU,
            -3.0 * std::f64::consts::FRAC_PI_2,
            -std::f64::consts::PI,
            -std::f64::consts::FRAC_PI_2,
            0.0,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            3.0 * std::f64::consts::FRAC_PI_2,
            std::f64::consts::TAU,
        ] {
            if (start..=end).contains(&angle) {
                result.push(angle);
            }
        }
        (start >= -std::f64::consts::TAU && end <= std::f64::consts::TAU).then_some(())?;
    }
    Some(result)
}

fn envelope_matches(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    geometry: &SurfaceGeometry,
) -> Result<bool, CodecError> {
    if !axis_permutation(geometry) {
        return Ok(false);
    }
    let Some(values) = envelope(body) else {
        return Ok(false);
    };
    let torus = matches!(
        geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
    );
    let Some(u) = parameters([values[0], values[2]], true) else {
        return Ok(false);
    };
    let Some(v) = parameters([values[1], values[3]], torus) else {
        return Ok(false);
    };
    let mut minimum = [f64::INFINITY; 3];
    let mut maximum = [f64::NEG_INFINITY; 3];
    for u in u {
        for v in &v {
            let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, geometry, u, *v),
            )?
            else {
                return Ok(false);
            };
            for (axis, coordinate) in [point.get().x, point.get().y, point.get().z]
                .into_iter()
                .enumerate()
            {
                minimum[axis] = minimum[axis].min(coordinate);
                maximum[axis] = maximum[axis].max(coordinate);
            }
        }
    }
    let scale = values.into_iter().map(f64::abs).fold(1.0, f64::max);
    Ok(minimum
        .into_iter()
        .chain(maximum)
        .zip(values[4..].iter())
        .all(|(actual, stored)| (actual - stored).abs() <= EPS_ENVELOPE_AGREEMENT * scale))
}

fn sweep_envelope_replay_matches(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    geometry: &SurfaceGeometry,
    surface_id: u32,
    offset: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<bool, CodecError> {
    let admitted = envelope_matches(ctx, body, geometry)?;
    if !admitted {
        losses.push(CreoLossCode::SweepEnvelopeReplayUnresolved.note(format!("Surface {surface_id} at byte {offset} has an angular envelope that conflicts with its first-instance carrier")));
    }
    Ok(admitted)
}

pub(in crate::decode) fn transfer_envelope_replay_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(0);
    }
    let schema_classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let associations = unique_surface_prototype_associations(scan)?;
    let parameters =
        crate::uniqueness::UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let mut transferred = 0_usize;
    for row in &scan.surfaces.rows {
        if schema_classes.get(row.feature_id)
            != Some(crate::feature::schema::SchemaClass::Protrusion)
        {
            continue;
        }
        let Some(record) = parameters.get(row.id) else {
            continue;
        };
        if envelope(&record.body).is_none() {
            continue;
        }
        if !matches!(
            row.kind,
            crate::surface::SurfaceKind::Cylinder | crate::surface::SurfaceKind::TorusOrSphere
        ) {
            continue;
        }
        let mut candidates = Vec::new();
        for (prototype, first, section, frame) in &associations {
            if first.feature_id != row.feature_id
                || first.kind != row.kind
                || first.offset >= row.offset
                || prototype.record().offset >= row.offset
                || !frame.contains(&row.offset)
            {
                continue;
            }
            candidates.push((first, section));
        }
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        let already_held = source_carriers.holds_surface(&id);
        let [(first, section)] = candidates.as_slice() else {
            if !already_held && !candidates.is_empty() {
                losses.push(CreoLossCode::SweepEnvelopeReplayUnresolved.note(format!(
                    "Surface {} at byte {} has {} qualifying first-instance prototypes",
                    row.id,
                    row.offset,
                    candidates.len()
                )));
            }
            continue;
        };
        let first_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            first.id,
        )?;
        let Some(first_surface) = ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == first_id)
        else {
            if !already_held {
                losses.push(CreoLossCode::SweepEnvelopeReplayUnresolved.note(format!(
                    "Surface {} at byte {} has no resolved first-instance carrier for surface {}",
                    row.id, row.offset, first.id
                )));
            }
            continue;
        };
        let geometry = source_carriers.surface_geometry(first_surface).clone();
        let mut ignored_losses = Vec::new();
        if !sweep_envelope_replay_matches(
            ctx,
            &record.body,
            &geometry,
            row.id,
            row.offset,
            if already_held {
                &mut ignored_losses
            } else {
                losses
            },
        )? {
            continue;
        }
        transferred = transferred
            .checked_add(usize::from(source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: section.name(),
                    offset: row.offset,
                    tag: "angular_envelope_carrier_replay",
                    object: format_args!("{}:{}", section.name(), row.id),
                },
            )?))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "envelope replay surface transfer count overflow",
                )
            })?;
    }
    if transferred != 0 {
        losses.push(CreoLossCode::CarrierSweepEnvelopeReplays.note(format!(
            "Transferred {transferred} analytic surfaces from complete angular-envelope replays."
        )));
    }
    Ok(transferred)
}

const EPS_SAMPLE_POINT: f64 = 1.0e-9;
const EPS_SAMPLE_PARAMETER: f64 = 1.0e-9;
const EPS_SAMPLE_ANGLE: f64 = 1.0e-9;

fn points_agree(left: [f64; 3], right: [f64; 3]) -> bool {
    left.into_iter().chain(right).all(f64::is_finite)
        && points_agree_within(left, right, EPS_SAMPLE_POINT)
}

fn circle_agrees(left: &CurveGeometry, right: &CurveGeometry) -> bool {
    let (
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(left)),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(right)),
    ) = (left, right)
    else {
        return false;
    };
    let a = left.frame().axis().as_raw();
    let b = right.frame().axis().as_raw();
    points_agree(left.center().get().into(), right.center().get().into())
        && (left.radius().get() - right.radius().get()).abs()
            <= EPS_SAMPLE_POINT * left.radius().get().max(1.)
        && (crate::vecmath::dot((*a).into(), (*b).into()) - 1.).abs() <= EPS_SAMPLE_POINT
}

fn owner_is_protrusion(
    scan: &ContainerScan,
    classes: &crate::decode::sketch_transfer::recipe::FeatureSchemaClasses<'_>,
    curve_id: u32,
) -> bool {
    let Some(row) = scan.curves.topology_row(curve_id) else {
        return false;
    };
    classes.get(row.feature_id) == Some(crate::feature::schema::SchemaClass::Protrusion)
}

fn paired_points(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &SourceUnitCarriers,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    if record.samples.len() < 2 {
        return Ok(None);
    }
    let [Some(first), Some(second)] = record.faces.map(|face| surfaces.unique(face)) else {
        return Ok(None);
    };
    let charts = [first, second].map(|surface| source_carriers.surface_geometry(surface));
    stored_samples::record_points(ctx, record, charts, |_, [first, second]| {
        points_agree_within(first, second, EPS_STORED_SAMPLE).then_some(first)
    })
}

fn angular_point_on_carrier(point: [f64; 3], carrier: CarrierEquation) -> bool {
    let Some((distance, radius)) = carrier.distance_and_radius(point) else {
        return false;
    };
    let size = match carrier {
        CarrierEquation::Plane(plane) => plane
            .origin
            .into_iter()
            .chain(point)
            .map(f64::abs)
            .fold(1.0, f64::max),
        _ => radius.unwrap_or(1.0).max(1.0),
    };
    distance.abs() <= EPS_STORED_SAMPLE * size
}

fn endpoints_on_incident_carriers(
    points: [[f64; 3]; 2],
    carriers: &[Vec<CarrierEquation>; 2],
) -> bool {
    points.into_iter().zip(carriers).all(|(point, incident)| {
        incident
            .iter()
            .all(|carrier| angular_point_on_carrier(point, *carrier))
    })
}

fn angular_endpoints_agree_with_topology(
    scan: &ContainerScan,
    record: &TwoChartPcurveSamples,
    points: &[[f64; 3]],
    surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &SourceUnitCarriers,
) -> bool {
    let Some(row) = scan.curves.topology_row(record.curve_id) else {
        return false;
    };
    let (Some(&first_point), Some(&last_point)) = (points.first(), points.last()) else {
        return false;
    };
    let Some(points) = crate::decode::analytic::pcurves::directed_pcurve_points(
        row.directions,
        [first_point, last_point],
    ) else {
        return false;
    };
    let Some(end_faces) = scan.topology.curve_end_faces().of(record.curve_id) else {
        return false;
    };
    let carriers = end_faces.map(|faces| {
        faces
            .filter_map(|face| {
                let surface = surfaces.unique(face)?;
                crate::decode::analytic::carriers::surface_carrier(
                    source_carriers.surface_geometry(surface),
                )
            })
            .collect()
    });
    endpoints_on_incident_carriers(points, &carriers)
}

fn admitted_angular_paired_points(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    record: &TwoChartPcurveSamples,
    surfaces: &ModelSurfaceIndex<'_>,
    unresolved_planes: &BTreeSet<u32>,
    source_carriers: &SourceUnitCarriers,
    mut losses: Option<&mut Vec<cadmpeg_ir::report::loss::LossNote>>,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    let mut withhold = |reason: &str| {
        if let Some(losses) = losses.as_deref_mut() {
            losses.push(CreoLossCode::AngularPcurvePairUnresolved.note(format!(
                "Curve {} at byte {} {reason}; its model constraints are withheld",
                record.curve_id, record.offset
            )));
        }
    };
    let points = if record
        .faces
        .iter()
        .any(|face| unresolved_planes.contains(face))
    {
        None
    } else {
        paired_points(ctx, record, surfaces, source_carriers)?
    };
    let Some(points) = points else {
        withhold("has no complete agreeing pair of admitted angular charts");
        return Ok(None);
    };
    if !angular_endpoints_agree_with_topology(scan, record, &points, surfaces, source_carriers) {
        withhold(
            "has no unique directed angular endpoint binding compatible with every admitted incident analytic carrier",
        );
        return Ok(None);
    }
    Ok(Some(points))
}

pub(in crate::decode) fn admit_angular_constraints(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    record: &TwoChartPcurveSamples,
    surfaces: &ModelSurfaceIndex<'_>,
    unresolved_planes: &BTreeSet<u32>,
    source_carriers: &SourceUnitCarriers,
    losses: Option<&mut Vec<cadmpeg_ir::report::loss::LossNote>>,
) -> Result<bool, CodecError> {
    Ok(admitted_angular_paired_points(
        ctx,
        scan,
        record,
        surfaces,
        unresolved_planes,
        source_carriers,
        losses,
    )?
    .is_some())
}

pub(in crate::decode) fn orient_sampled_circle(
    geometry: &CurveGeometry,
    samples: &[[f64; 3]],
    endpoints: [[f64; 3]; 2],
) -> Option<(CurveGeometry, [f64; 2])> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = geometry else {
        return None;
    };
    let first = *samples.first()?;
    let last = *samples.last()?;
    let forward = points_agree(first, endpoints[0]) && points_agree(last, endpoints[1]);
    let reversed = points_agree(first, endpoints[1]) && points_agree(last, endpoints[0]);
    if !forward && !reversed {
        return None;
    }
    if samples.len() < 3
        || samples
            .iter()
            .any(|point| !curve_contains_points(geometry, [*point; 2]))
    {
        return None;
    }
    let center = circle.center().get();
    let reference = Vector3::from(normalize(
        Point3::from(endpoints[0]).vector_from(center).into(),
    )?);
    let from_start = |axis: Vector3| {
        CircleCurve::try_new(center, axis, reference, circle.radius().get())
            .ok()
            .map(SolvedCurveGeometry::Circle)
    };
    let axis = *circle.frame().axis().as_raw();
    let along = from_start(axis)?;
    let end = |circle: &SolvedCurveGeometry| {
        if points_agree(endpoints[0], endpoints[1]) {
            Some(std::f64::consts::TAU)
        } else {
            conic_angle(circle, endpoints[1].into())
                .map(|angle| f64::rem_euclid(angle, std::f64::consts::TAU))
        }
    };
    let mut angles = samples[1..samples.len().checked_sub(1)?]
        .iter()
        .map(|&sample| conic_angle(&along, sample.into()))
        .collect::<Option<Vec<_>>>()?;
    if !forward {
        angles.reverse();
    }
    let ends = [0.0, f64::rem_euclid(end(&along)?, std::f64::consts::TAU)];
    let turned =
        if sampled_arc_runs_forward(ends, &angles, std::f64::consts::TAU, EPS_SAMPLE_ANGLE)? {
            along
        } else {
            from_start(axis.scale(-1.0))?
        };
    let span = end(&turned)?;
    (span > EPS_SAMPLE_ANGLE).then_some((CurveGeometry::Solved(turned), [0., span]))
}

fn circle_on_surface(circle: &CircleCurve, surface: &SurfaceGeometry) -> bool {
    let center: [f64; 3] = circle.center().get().into();
    let axis = *circle.frame().axis().as_raw();
    let axis = [axis.x, axis.y, axis.z];
    let radius = circle.radius().get();
    let vector = |v: &Vector3| [v.x, v.y, v.z];
    let length = |v: [f64; 3]| v[0].hypot(v[1]).hypot(v[2]);
    let cross_len = |a: [f64; 3], b: [f64; 3]| length(crate::vecmath::cross(a, b));
    let relative = |origin: Point3| {
        let origin: [f64; 3] = origin.into();
        let offset: [f64; 3] = std::array::from_fn(|i| center[i] - origin[i]);
        offset.into_iter().all(f64::is_finite).then_some(offset)
    };
    let parallel = |other: [f64; 3]| cross_len(axis, other) <= EPS_SAMPLE_ANGLE;
    let tolerance = |offset: [f64; 3], scale: f64| {
        EPS_SAMPLE_POINT
            * offset
                .into_iter()
                .map(f64::abs)
                .fold(radius.max(scale).max(1.), f64::max)
    };
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
            let Some(offset) = relative(plane.origin().get()) else {
                return false;
            };
            parallel::planes(
                (plane.origin().get(), *plane.frame().axis()),
                (circle.center().get(), *circle.frame().axis()),
                EPS_SAMPLE_ANGLE,
            )
            .is_some_and(|(_, distance)| distance.abs() <= tolerance(offset, 0.))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
            let Some(offset) = relative(cylinder.origin().get()) else {
                return false;
            };
            let tolerance = tolerance(offset, cylinder.radius().get());
            parallel::cylinders(
                (
                    (cylinder.origin().get(), *cylinder.frame().axis()),
                    cylinder.radius().get(),
                ),
                ((circle.center().get(), *circle.frame().axis()), radius),
                tolerance,
                EPS_SAMPLE_ANGLE,
            )
            .is_some()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
            if (cone.ratio().get() - 1.0).abs() > EPS_SAMPLE_POINT {
                return false;
            }
            let other_axis = vector(cone.frame().axis().as_raw());
            let Some(offset) = relative(cone.origin().get()) else {
                return false;
            };
            let axial = dot(offset, other_axis);
            let expected_radius = cone.radius().get() + axial * cone.half_angle().get().tan();
            let tolerance = tolerance(offset, expected_radius.abs());
            expected_radius > 0.0
                && parallel::lines(
                    (cone.origin().get(), *cone.frame().axis()),
                    (circle.center().get(), *circle.frame().axis()),
                    EPS_SAMPLE_ANGLE,
                )
                .is_some_and(|(_, distance)| distance <= tolerance)
                && (radius - expected_radius).abs() <= tolerance
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
            let other_axis = vector(torus.frame().axis().as_raw());
            let Some(offset) = relative(torus.center().get()) else {
                return false;
            };
            let major = torus.major_radius().get();
            let minor = torus.minor_radius().get().abs();
            let tolerance = tolerance(offset, major.max(minor));
            let height = dot(offset, other_axis);
            if parallel(other_axis) {
                cross_len(offset, other_axis) <= tolerance
                    && ((radius - major).hypot(height) - minor).abs() <= tolerance
            } else {
                dot(axis, other_axis).abs() <= EPS_SAMPLE_ANGLE
                    && height.abs() <= tolerance
                    && (length(offset) - major).abs() <= tolerance
                    && dot(offset, axis).abs() <= tolerance
                    && (radius - minor).abs() <= tolerance
            }
        }
        _ => false,
    }
}

fn chart_circle(
    record: &TwoChartPcurveSamples,
    path: usize,
    surface: &SurfaceGeometry,
) -> Option<CurveGeometry> {
    if record.samples.len() < 3
        || !matches!(
            surface,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Torus(_)
            )
        )
    {
        return None;
    }
    let mut endpoints = [record.samples.first()?[path], record.samples.last()?[path]];
    let constant = (0..2).find(|coordinate| {
        record.samples.iter().all(|sample| {
            (sample[path][*coordinate] - endpoints[0][*coordinate]).abs() <= EPS_SAMPLE_PARAMETER
        })
    })?;
    endpoints[1][constant] = endpoints[0][constant];
    linear_pcurve_carrier(surface, endpoints).filter(|candidate| {
        matches!(
            candidate,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )
    })
}

type SampledCarrierPoints = (CurveGeometry, Vec<[f64; 3]>);

fn sampled_carrier_from_points(
    record: &TwoChartPcurveSamples,
    points: Vec<[f64; 3]>,
    surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &SourceUnitCarriers,
) -> Option<SampledCarrierPoints> {
    let mut selected = None;
    for (path, face) in record.faces.into_iter().enumerate() {
        let surface = surfaces.unique(face)?;
        let Some(candidate) = chart_circle(record, path, source_carriers.surface_geometry(surface))
        else {
            continue;
        };
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &candidate else {
            continue;
        };
        if !record.faces.into_iter().all(|face| {
            surfaces.unique(face).is_some_and(|surface| {
                circle_on_surface(circle, source_carriers.surface_geometry(surface))
            })
        }) {
            return None;
        }
        if points
            .iter()
            .any(|point| !curve_contains_points(&candidate, [*point; 2]))
        {
            return None;
        }
        let (&first_point, &last_point) = (points.first()?, points.last()?);
        let (candidate, _) = orient_sampled_circle(&candidate, &points, [first_point, last_point])?;
        if selected
            .as_ref()
            .is_some_and(|previous| !circle_agrees(previous, &candidate))
        {
            return None;
        }
        selected = Some(candidate);
    }
    selected.map(|geometry| (geometry, points))
}

fn sampled_carrier(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: &ModelSurfaceIndex<'_>,
    source_carriers: &SourceUnitCarriers,
) -> Result<Option<SampledCarrierPoints>, CodecError> {
    let Some(points) = paired_points(ctx, record, surfaces, source_carriers)? else {
        return Ok(None);
    };
    Ok(sampled_carrier_from_points(
        record,
        points,
        surfaces,
        source_carriers,
    ))
}

pub(in crate::decode) fn transfer_sampled_sweep_circles(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    let chart_paths = ChartPaths::new(&scan.curves.two_chart_pcurves);
    let surfaces = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let unresolved_planes = unresolved_plane_chart_ids(scan, source_carriers);
    let classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let mut circles = Vec::new();
    for record in &scan.curves.two_chart_pcurves {
        if !scan
            .curves
            .angular_two_chart_curve_ids
            .contains(&record.curve_id)
            || !owner_is_protrusion(scan, &classes, record.curve_id)
        {
            continue;
        }
        let Some(points) = admitted_angular_paired_points(
            ctx,
            scan,
            record,
            &surfaces,
            &unresolved_planes,
            source_carriers,
            None,
        )?
        else {
            continue;
        };
        if chart_paths.of(record.curve_id).len() != 1 {
            losses.push(
                CreoLossCode::SampledPcurveCarrierUnresolved
                    .note(format!(
                        "Curve {} at byte {} has multiple complete sweep sample paths; its circular construction remains native",
                        record.curve_id, record.offset
                    ))
                    .about(record.curve_id),
            );
            continue;
        }
        let id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_CURVE,
            record.curve_id,
        )?;
        if source_carriers.holds_curve(&id) {
            continue;
        }
        let mut circular = false;
        for (path, face) in record.faces.into_iter().enumerate() {
            if let Some(surface) = surfaces.unique(face) {
                circular |=
                    chart_circle(record, path, source_carriers.surface_geometry(surface)).is_some();
            }
        }
        if !circular {
            continue;
        }
        let Some((geometry, _)) =
            sampled_carrier_from_points(record, points, &surfaces, source_carriers)
        else {
            losses.push(
                CreoLossCode::SampledPcurveCarrierUnresolved
                    .note(format!(
                        "Curve {} at byte {} has no unique circular sweep construction from its complete paired charts",
                        record.curve_id, record.offset
                    ))
                    .about(record.curve_id),
            );
            continue;
        };
        circles.push((record, id, geometry));
    }
    let mut transferred = 0_usize;
    for (record, id, geometry) in circles {
        transferred = transferred
            .checked_add(usize::from(source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: "VisibGeom",
                    offset: record.offset,
                    tag: "sampled_sweep_circle",
                    object: format_args!("VisibGeom:{}", record.curve_id),
                },
            )?))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("sampled sweep circle transfer count overflow")
            })?;
    }
    if transferred != 0 {
        losses.push(CreoLossCode::CarrierSampledSweepCircles.note(format!(
            "Transferred {transferred} circular boundaries from complete paired sweep charts."
        )));
    }
    Ok(transferred)
}

pub(in crate::decode) enum SampledCircleRange {
    Unrelated,
    Refused(Box<cadmpeg_ir::report::loss::LossNote>),
    Admitted([f64; 2]),
}

fn admit_sampled_circle_range(
    geometry: &mut CurveGeometry,
    points: Option<&[[f64; 3]]>,
    endpoints: [[f64; 3]; 2],
    refusal: impl FnOnce() -> cadmpeg_ir::report::loss::LossNote,
) -> SampledCircleRange {
    match points.and_then(|points| orient_sampled_circle(geometry, points, endpoints)) {
        Some((oriented, range)) => {
            *geometry = oriented;
            SampledCircleRange::Admitted(range)
        }
        None => SampledCircleRange::Refused(Box::new(refusal())),
    }
}

pub(in crate::decode) fn sampled_sweep_circle_range(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    geometry: &mut CurveGeometry,
    (records, faces): (&[&TwoChartPcurveSamples], [u32; 2]),
    surfaces: &[Surface],
    endpoints: [[f64; 3]; 2],
    source_carriers: &SourceUnitCarriers,
) -> Result<SampledCircleRange, CodecError> {
    let Some(record) = records.iter().find(|record| record.samples.len() > 2) else {
        return Ok(SampledCircleRange::Unrelated);
    };
    if !scan
        .curves
        .angular_two_chart_curve_ids
        .contains(&record.curve_id)
        || !matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )
        || !owner_is_protrusion(
            scan,
            &crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan),
            record.curve_id,
        )
    {
        return Ok(SampledCircleRange::Unrelated);
    }
    let surfaces = &ModelSurfaceIndex::new(surfaces);
    let unresolved_planes = unresolved_plane_chart_ids(scan, source_carriers);
    let Some(points) = admitted_angular_paired_points(
        ctx,
        scan,
        record,
        surfaces,
        &unresolved_planes,
        source_carriers,
        None,
    )?
    else {
        return Ok(SampledCircleRange::Unrelated);
    };
    let Some((_, points)) = sampled_carrier_from_points(record, points, surfaces, source_carriers)
    else {
        return Ok(SampledCircleRange::Unrelated);
    };
    let matching_points = (records.len() == 1
        && (record.faces == faces || record.faces == [faces[1], faces[0]]))
    .then_some(points.as_slice());
    Ok(admit_sampled_circle_range(
        geometry,
        matching_points,
        endpoints,
        || {
            CreoLossCode::SampledPcurveCarrierUnresolved
                .note(format!(
                    "Curve {} at byte {} has no unique ordered circular sweep interval; its interval remains native",
                    record.curve_id, record.offset
                ))
                .about(record.curve_id)
        },
    ))
}

pub(in crate::decode) fn sampled_hole_circle_range(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    geometry: &mut CurveGeometry,
    (records, faces): (&[&TwoChartPcurveSamples], [u32; 2]),
    surfaces: &[Surface],
    endpoints: [[f64; 3]; 2],
    source_carriers: &SourceUnitCarriers,
) -> Result<SampledCircleRange, CodecError> {
    let Some(record) = records.first() else {
        return Ok(SampledCircleRange::Unrelated);
    };
    let Some(row) = scan.curves.topology_row(record.curve_id) else {
        return Ok(SampledCircleRange::Unrelated);
    };
    let classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    if classes.get(row.feature_id) != Some(crate::feature::schema::SchemaClass::Hole)
        || row.type_byte != 0
        || !matches!(geometry.solved(), Some(SolvedCurveGeometry::Circle(_)))
    {
        return Ok(SampledCircleRange::Unrelated);
    }
    let points = (|| -> Result<Option<Vec<[f64; 3]>>, CodecError> {
        let row_faces = row.faces.map(|face| face.map(std::num::NonZeroU32::get));
        let face_pair = faces.map(Some);
        if records.len() > 1
            || (row_faces != face_pair && row_faces != [face_pair[1], face_pair[0]])
            || record.samples.len() < 3
            || (record.faces != faces && record.faces != [faces[1], faces[0]])
        {
            return Ok(None);
        }
        let index = ModelSurfaceIndex::new(surfaces);
        let kinds = record.faces.map(|id| {
            index
                .unique(id)
                .map(|surface| source_carriers.surface_geometry(surface))
        });
        let (revolved_face, is_cone) = match kinds {
            [Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)))] => {
                (record.faces[0], false)
            }
            [Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)))] => {
                (record.faces[1], false)
            }
            [Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)))] => {
                (record.faces[0], true)
            }
            [Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)))] => {
                (record.faces[1], true)
            }
            _ => return Ok(None),
        };
        let Some(revolved_surface) = index.unique(revolved_face) else {
            return Ok(None);
        };
        let sid = revolved_surface.id.as_str();
        let bounded_owner = if sid.starts_with("creo:visibgeom:surface#") {
            let owners = scan.surfaces.rows.iter().filter(|s| s.id == revolved_face);
            let expected = if is_cone {
                crate::surface::SurfaceKind::Cone
            } else {
                crate::surface::SurfaceKind::Cylinder
            };
            cadmpeg_core::decode::exactly_one(owners)
                .is_some_and(|o| o.feature_id == row.feature_id && o.kind == expected)
                && (is_cone
                    || crate::surface::unique_surface_parameter(
                        &scan.surfaces.parameters,
                        revolved_face,
                    )
                    .and_then(crate::surface::SurfaceParameterRecord::positional_cylinder_frame)
                    .and_then(|frame| frame.length())
                    .is_some())
        } else if !is_cone && sid.starts_with("creo:actdatums:surface#") {
            let owners = scan
                .planes
                .datum_cylinders
                .iter()
                .filter(|s| s.id == revolved_face);
            cadmpeg_core::decode::exactly_one(owners)
                .is_some_and(|o| o.feature_id == row.feature_id && o.frame.length().is_some())
        } else {
            false
        };
        let unresolved = unresolved_plane_chart_ids(scan, source_carriers);
        if !bounded_owner || record.faces.iter().any(|face| unresolved.contains(face)) {
            return Ok(None);
        }
        Ok(sampled_carrier(ctx, record, &index, source_carriers)?.map(|(_, points)| points))
    })()?;
    Ok(admit_sampled_circle_range(
        geometry,
        points.as_deref(),
        endpoints,
        || {
            CreoLossCode::HoleCircleIntervalUnresolved.note(format!(
                "Hole curve {} at byte {} retains an unresolved owned plane/cylinder sample pair or ordered circle interval",
                record.curve_id, record.offset
            ))
        },
    ))
}

const EPS_HOLE_GENERATOR_RADIUS: f64 = 1.0e-9;

fn hole_generator(
    (curve_id, offset): (u32, usize),
    patches: &[CylinderPatch; 2],
    paths: [[[f64; 2]; 2]; 2],
    points: [[f64; 3]; 2],
) -> Result<CurveGeometry, Box<cadmpeg_ir::report::loss::LossNote>> {
    shared_generator(patches, paths, points).ok_or_else(|| {
        Box::new(CreoLossCode::HoleGeneratorUnresolved.note(format!(
            "Hole curve {curve_id} at byte {offset} retains an unresolved shared cylinder-boundary generator or endpoint path"
        )))
    })
}

type ActDatumsCache<'a> = std::collections::BTreeMap<
    usize,
    Option<(
        &'a [u8],
        Vec<(crate::surface::SurfaceRow, usize)>,
        scalar::ScalarCache,
    )>,
>;

fn hole_generator_patch<'a>(
    scan: &'a ContainerScan<'_>,
    face: u32,
    owner: u32,
    surface: &Surface,
    source: &SourceUnitCarriers,
    actdatums: &mut ActDatumsCache<'a>,
) -> Option<CylinderPatch> {
    let (frame, bounds) = if surface.id.as_str().starts_with("creo:visibgeom:surface#") {
        let row = crate::surface::unique_surface_row(&scan.surfaces.rows, face)?;
        (row.feature_id == owner && row.kind == crate::surface::SurfaceKind::Cylinder)
            .then_some(())?;
        let parameter = crate::surface::unique_surface_parameter(&scan.surfaces.parameters, face)?;
        let frame = parameter.positional_cylinder_frame()?;
        let cache = scalar::ScalarCache::from_section(&parameter.body);
        let bounds = crate::surface::cylinder_frame_readers::bounded_rotation_parameter_bounds(
            &parameter.body,
            frame,
            &cache,
        )?;
        (frame, bounds)
    } else if surface.id.as_str().starts_with("creo:actdatums:surface#") {
        let datum = cadmpeg_core::decode::exactly_one(
            scan.planes
                .datum_cylinders
                .iter()
                .filter(|datum| datum.id == face),
        )?;
        (datum.feature_id == owner).then_some(())?;
        let section =
            cadmpeg_core::decode::exactly_one(scan.framing.sections.iter().filter(|section| {
                section.name() == "ActDatums" && section.contains(datum.offset_in_payload)
            }))?;
        let (payload, rows, cache) = actdatums
            .entry(section.offset())
            .or_insert_with(|| {
                let payload = crate::container::section_region(&scan.framing.data, section)?;
                let rows = crate::surface::counted_row_bounds(payload);
                let cache = scalar::ScalarCache::from_section(payload);
                Some((payload, rows, cache))
            })
            .as_ref()?;
        let offset = datum.offset_in_payload.checked_sub(section.offset())?;
        let bounds = crate::surface::cylinder_frame_readers::counted_rotation_parameter_bounds(
            payload,
            rows,
            cache,
            (face, owner, offset),
            datum.frame,
        )?;
        (datum.frame, bounds)
    } else {
        return None;
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
        source.surface_geometry(surface)
    else {
        return None;
    };
    points_agree(frame.frame().origin(), cylinder.origin().get().into()).then_some(())?;
    points_agree(
        frame.frame().axis(),
        <[f64; 3]>::from(*cylinder.frame().axis().as_raw()),
    )
    .then_some(())?;
    points_agree(
        frame.frame().ref_direction(),
        <[f64; 3]>::from(*cylinder.frame().reference().as_raw()),
    )
    .then_some(())?;
    ((frame.radius().get() - cylinder.radius().get()).abs()
        <= EPS_HOLE_GENERATOR_RADIUS * frame.radius().get().max(1.))
    .then_some(())?;
    Some(CylinderPatch { frame, bounds })
}

pub(in crate::decode) fn transfer_hole_generators(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source: &mut SourceUnitCarriers,
    points: &std::collections::BTreeMap<u32, [[f64; 3]; 2]>,
) -> Result<BTreeSet<CurveId>, CodecError> {
    let classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let index = ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let curve_params =
        crate::uniqueness::UniqueById::new(&scan.curves.parameters, |record| record.curve_id);
    let rows = scan.curves.topology_rows.iter().filter(|row| {
        row.type_byte == 1
            && classes.get(row.feature_id) == Some(crate::feature::schema::SchemaClass::Hole)
    });
    let mut candidates =
        ctx.alloc_filled(rows.clone().count(), None, "stage Creo hole generators")?;
    let mut actdatums = std::collections::BTreeMap::new();
    for (row, candidate) in rows.zip(&mut candidates) {
        if scan.curves.topology_row(row.id).is_none() {
            continue;
        }
        let id =
            crate::identity::compose_checked::<CurveId>(&crate::identity::VISIBGEOM_CURVE, row.id)?;
        if source.holds_curve(&id) {
            continue;
        }
        let Some(points) = points.get(&row.id).copied() else {
            continue;
        };
        let Some(param_record) = curve_params.get(row.id) else {
            continue;
        };
        let Some((record, [first, second], paths)) =
            resolve_curve_generator(param_record, row, |face| {
                hole_generator_patch(
                    scan,
                    face,
                    row.feature_id,
                    index.unique(face)?,
                    source,
                    &mut actdatums,
                )
            })
        else {
            continue;
        };
        match hole_generator((row.id, record.offset), &[first, second], paths, points) {
            Ok(geometry) => *candidate = Some((id, row.id, record.offset, geometry)),
            Err(loss) => losses.push(*loss),
        }
    }
    let mut transferred = BTreeSet::new();
    for (id, curve, offset, geometry) in candidates.into_iter().flatten() {
        let record = CarrierRecord {
            section: "VisibGeom",
            offset,
            tag: "bounded_hole_generator",
            object: format_args!("VisibGeom:{curve}"),
        };
        if source.admit_row_curve(ctx, ir, annotations, id.clone(), geometry, record)? {
            transferred.insert(id);
        }
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;
