// SPDX-License-Identifier: Apache-2.0
//! Revolution axes, section profile refs, and geometry-generator features.

use super::super::sketch::coordinates::resolved_section_points;
use super::super::sketch::intersect::section_point_in_model;
use super::super::uniqueness::unique_feature_profile_definition;
use crate::container::ContainerScan;
use crate::decode::analytic::pcurves::NamedSurfaces;
use crate::decode::operation::{Profile, RevolutionAxis};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::uniqueness::exactly_one;
use crate::vecmath::normalize;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3, UnitVector3};
use cadmpeg_ir::topology::parallel;
use std::collections::{BTreeMap, BTreeSet};

const EPS_FULL_TURN: f64 = 1.0e-12;
const EPS_DIRECTION_COMPONENT: f64 = 1.0e-12;
const AXIS_ALIGNMENT_SINE: f64 = 1.414_213_562_337_74e-5;
const EPS_AXIS_OFFSET: f64 = 1.0e-9;

#[cfg(test)]
pub(in super::super) fn resolved_revolution_axis(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
) -> Result<Option<RevolutionAxis>, cadmpeg_core::CodecError> {
    resolved_revolution_axis_with_points(ctx, definition, transform, None)
}

fn resolved_revolution_axis_with_points(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
    cached_points: Option<&BTreeMap<u32, [f64; 2]>>,
) -> Result<Option<RevolutionAxis>, cadmpeg_core::CodecError> {
    let Some(segments) = definition
        .variables
        .as_ref()
        .and(definition.segments.as_ref())
        .filter(|segments| segments.is_complete())
    else {
        return Ok(None);
    };
    let points = match cached_points {
        Some(points) => points.clone(),
        None => resolved_section_points(ctx, definition)?,
    };
    // Each line on the axis of the section is on the same model line. The one
    // nearest to the axis states it, the others are rounded.
    let lines = segments
        .rows
        .ordinary()
        .filter(|segment| {
            matches!(
                segment.kind,
                crate::feature::definitions::FeatureSegmentKind::Line(_)
            )
        })
        .filter_map(|segment| {
            let start = points.get(&segment.point_ids()[0])?;
            let end = points.get(&segment.point_ids()[1])?;
            let scale = start
                .iter()
                .chain(end.iter())
                .copied()
                .map(f64::abs)
                .fold(1.0, f64::max);
            let offset = start[0].abs().max(end[0].abs());
            if offset > EPS_FULL_TURN * scale || start == end {
                return None;
            }
            let start = section_point_in_model(transform, *start);
            let end = section_point_in_model(transform, *end);
            let direction = normalize(std::array::from_fn(|axis| end[axis] - start[axis]))?;
            Some((
                offset,
                RevolutionAxis {
                    origin: FinitePoint3::new(Point3::from(start))?,
                    direction: NonzeroVector3::new(Vector3::from(direction))?,
                },
            ))
        })
        .collect::<Vec<_>>();
    let Some(nearest) = lines.iter().map(|(offset, _)| *offset).reduce(f64::min) else {
        return Ok(None);
    };
    let mut nearest = lines
        .into_iter()
        .filter(|(offset, _)| *offset <= nearest)
        .map(|(_, axis)| axis);
    let axis = nearest.next();
    Ok(axis
        .filter(|axis| nearest.all(|other| other.direction.get().dot(axis.direction.get()) > 0.0)))
}

pub(in super::super) fn full_turn_revolution_carrier_axis(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    angle: Option<PositiveAngle>,
) -> Option<RevolutionAxis> {
    let angle = angle?.get();
    if (angle.abs() - std::f64::consts::TAU).abs() > EPS_FULL_TURN {
        return None;
    }

    let rows = scan
        .surfaces
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id);
    let mut axes = Vec::new();
    let mut plane_normals = Vec::new();
    let mut sphere_centers = Vec::new();
    let mut saw_row = false;
    for row in rows {
        saw_row = true;
        if crate::surface::unique_surface_row(&scan.surfaces.rows, row.id) != Some(row) {
            return None;
        }
        let SurfaceGeometry::Solved(surface) = source_carriers
            .visible_surface(ir, row.id)
            .and_then(NamedSurfaces::unique)?
        else {
            return None;
        };
        match surface {
            SolvedSurfaceGeometry::Plane(plane) => plane_normals.push(*plane.frame().axis()),
            SolvedSurfaceGeometry::Sphere(sphere) => sphere_centers.push(sphere.center().get()),
            _ => {
                let (origin, axis) = surface.revolution_axis()?;
                axes.push((origin.get(), axis));
            }
        }
    }
    if !saw_row {
        return None;
    }
    let [(first_origin, first_direction), rest @ ..] = axes.as_slice() else {
        return None;
    };
    let mut direction = first_direction.to_unit_length();
    if <[f64; 3]>::from(*direction.as_raw())
        .iter()
        .find(|component| component.abs() > EPS_DIRECTION_COMPONENT)
        .is_some_and(|component| component.is_sign_negative())
    {
        direction = direction.negated();
    }
    let origin = Point3::from(<[f64; 3]>::from(
        direction.perpendicular_part(Vector3::from(<[f64; 3]>::from(*first_origin))),
    ));
    let limit = axes
        .iter()
        .map(|(origin, _)| origin)
        .chain(&sphere_centers)
        .flat_map(|point| <[f64; 3]>::from(*point))
        .map(f64::abs)
        .fold(1.0, f64::max)
        * EPS_AXIS_OFFSET;
    let on_axis = |(point, along): (Point3, UnitVector3)| {
        parallel::lines((origin, direction), (point, along), AXIS_ALIGNMENT_SINE)
            .is_some_and(|(_, distance)| distance <= limit)
    };
    let one_axis = rest
        .iter()
        .all(|(origin, axis)| on_axis((*origin, axis.to_unit_length())))
        && sphere_centers
            .iter()
            .all(|center| on_axis((*center, direction)))
        && plane_normals.iter().all(|normal| {
            parallel::directions(direction, normal.to_unit_length(), AXIS_ALIGNMENT_SINE).is_some()
        });
    if !one_axis {
        return None;
    }
    Some(RevolutionAxis {
        origin: FinitePoint3::new(origin)?,
        direction: NonzeroVector3::from(direction),
    })
}

pub(in super::super) fn revolution_axis_for_transfer(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    section: (
        &crate::feature::definitions::FeatureDefinition,
        &crate::placement::FeatureSectionTransform,
    ),
    extent: Option<PositiveAngle>,
) -> Result<Option<RevolutionAxis>, cadmpeg_core::CodecError> {
    let (definition, transform) = section;
    let points = source_carriers.resolved_section_points(ctx, definition)?;
    if let Some(axis) =
        resolved_revolution_axis_with_points(ctx, definition, transform, Some(&points))?
    {
        Ok(Some(axis))
    } else {
        Ok(full_turn_revolution_carrier_axis(
            scan,
            ir,
            source_carriers,
            feature_id,
            extent,
        ))
    }
}

pub(super) fn feature_revolution_axis_for_transfer(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    extent: Option<PositiveAngle>,
) -> Result<Option<RevolutionAxis>, cadmpeg_core::CodecError> {
    let definition = unique_feature_profile_definition(
        &scan.features.definitions,
        &scan.features.section_transforms,
        feature_id,
    );
    let mut transforms = scan
        .features
        .section_transforms
        .iter()
        .filter(|transform| transform.feature_id == Some(feature_id));
    let transform = transforms.next().filter(|_| transforms.next().is_none());
    let axis = match definition.zip(transform) {
        Some((definition, transform)) => {
            let points = source_carriers.resolved_section_points(ctx, definition)?;
            resolved_revolution_axis_with_points(ctx, definition, transform, Some(&points))?
        }
        None => None,
    };
    if let Some(axis) = axis {
        Ok(Some(axis))
    } else {
        Ok(full_turn_revolution_carrier_axis(
            scan,
            ir,
            source_carriers,
            feature_id,
            extent,
        ))
    }
}

pub(in super::super) fn section_profile_ref(
    source_carriers: &SourceUnitCarriers,
    native_ref: String,
) -> Profile {
    let native_scope = native_ref.strip_prefix("creo:featdefs:sketch#");
    let Some(section) =
        exactly_one(
            source_carriers
                .sections()
                .iter()
                .filter(|section| match native_scope {
                    Some(scope) => {
                        section.id.as_str().strip_prefix("creo:model:sketch#") == Some(scope)
                    }
                    None => section.id.as_str() == native_ref,
                }),
        )
    else {
        return Profile::Native(native_ref);
    };
    if section.profiles.is_empty() {
        Profile::Native(native_ref)
    } else {
        Profile::Sketch(section.id.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct GeometryGeneratorFeature {
    pub(in super::super) feature_id: u32,
    pub(in super::super) offset: usize,
    pub(in super::super) surface_ids: Vec<u32>,
    pub(in super::super) curve_ids: Vec<u32>,
}

pub(in super::super) fn geometry_generator_features(
    scan: &ContainerScan,
) -> Vec<GeometryGeneratorFeature> {
    let mut operation_feature_ids = BTreeSet::new();
    for operation in &scan.features.operations {
        operation_feature_ids.insert(operation.feature_id);
    }
    let mut row_feature_ids = BTreeSet::new();
    for row in &scan.features.rows {
        row_feature_ids.insert(row.feature_id);
    }
    let mut datum_feature_ids = BTreeSet::new();
    for datum in &scan.planes.datums {
        datum_feature_ids.insert(datum.feature_id);
    }
    let mut generators = BTreeMap::<u32, GeometryGeneratorFeature>::new();
    let mut record = |feature_id: u32, offset: usize, surface: Option<u32>, curve: Option<u32>| {
        if feature_id == 0 {
            return;
        }
        let generator = generators
            .entry(feature_id)
            .or_insert_with(|| GeometryGeneratorFeature {
                feature_id,
                offset,
                surface_ids: Vec::new(),
                curve_ids: Vec::new(),
            });
        generator.offset = generator.offset.min(offset);
        generator.surface_ids.extend(surface);
        generator.curve_ids.extend(curve);
    };
    for row in &scan.surfaces.rows {
        record(row.feature_id, row.offset, Some(row.id), None);
    }
    for row in &scan.curves.topology_rows {
        record(row.feature_id, row.offset, None, Some(row.id));
    }
    let mut output = Vec::new();
    for generator in generators.into_values() {
        if operation_feature_ids.contains(&generator.feature_id)
            || row_feature_ids.contains(&generator.feature_id)
            || datum_feature_ids.contains(&generator.feature_id)
        {
            continue;
        }
        output.push(generator);
    }
    output.as_mut_slice().sort_by_key(|left| left.offset);
    output
}

pub(in super::super) fn model_feature_order(
    scan: &ContainerScan,
) -> Result<BTreeMap<IrFeatureId, usize>, CodecError> {
    let mut order = BTreeMap::new();
    let mut numeric_ids = BTreeSet::new();
    for feature_id in scan
        .planes
        .datums
        .iter()
        .map(|datum| datum.feature_id)
        .chain(
            geometry_generator_features(scan)
                .into_iter()
                .map(|generator| generator.feature_id),
        )
        .chain(
            scan.features
                .operations
                .iter()
                .map(|operation| operation.feature_id),
        )
        .chain(scan.features.rows.iter().map(|row| row.feature_id))
    {
        if !numeric_ids.insert(feature_id) {
            continue;
        }
        let text = format!("creo:model:feature#{feature_id}");
        let id = IrFeatureId::mint(text)
            .map_err(|_| CodecError::Malformed("constructed Creo feature ID is invalid".into()))?;
        let index = order.len();
        order.insert(id, index);
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::{resolved_revolution_axis, Point3, RevolutionAxis, Vector3};
    use crate::feature::definitions::{
        FeatureSectionPoint, FeatureSegment, FeatureSegmentKind, FeatureSegmentTable,
        FeatureVariableTable,
    };
    use crate::feature::segment_rows::SegmentRow;
    use crate::placement::FeatureSectionTransform;
    use crate::test_support::blank_definition;

    /// The axis that a section states whose lines go through `lines` of `[u, v]`.
    fn axis_of(lines: &[[[f64; 2]; 2]]) -> Option<RevolutionAxis> {
        let mut definition = blank_definition(40, None);
        let points = lines
            .iter()
            .flatten()
            .zip(1..)
            .map(|([u, v], point_id)| FeatureSectionPoint {
                point_id,
                u: Some(*u),
                v: Some(*v),
            })
            .collect();
        definition.variables = Some(crate::feature::definitions::test_support::with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 0,
            },
            points,
        ));
        definition.segments = Some(FeatureSegmentTable {
            declared_count: u32::try_from(lines.len()).expect("a short table"),
            has_elided_prototype: false,
            entity_ref: None,
            rows: (1..)
                .step_by(2)
                .take(lines.len())
                .map(|point| {
                    SegmentRow::Ordinary(FeatureSegment {
                        kind: FeatureSegmentKind::Line([point, point + 1]),
                        directions: [None; 3],
                        center_id: None,
                        arc_orientation: None,
                        vertical_horizontal: None,
                        radius_ref: None,
                        radius2_ref: None,
                        external_id: point,
                        body: Vec::new(),
                        offset: 0,
                    })
                })
                .collect(),
            offset: 0,
        });
        let transform = FeatureSectionTransform::new(
            40,
            Some(40),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section frame");
        crate::decode::with_service_context(|ctx| {
            resolved_revolution_axis(ctx, &definition, &transform)
        })
        .expect("axis resolve")
    }

    #[test]
    fn resolved_revolution_axis_accepts_solver_rounding_near_zero_u() {
        assert!(axis_of(&[[[1.0e-17, 0.0], [1.0e-17, 10.0]]]).is_some());
    }

    #[test]
    fn a_profile_line_on_the_axis_does_not_hide_the_axis() {
        let stated = [[0.0, -5.0], [0.0, 20.0]];
        let rounded = [[1.0e-17, 10.0], [1.0e-17, 0.0]];
        let axis = axis_of(&[rounded, stated]).expect("one axis");
        assert_eq!(axis.origin.get(), Point3::new(0.0, -5.0, 0.0));
        assert_eq!(axis.direction.get(), Vector3::new(0.0, 1.0, 0.0));
        assert!(axis_of(&[stated, [[0.0, 0.0], [0.0, 10.0]]]).is_some());
    }

    #[test]
    fn two_opposed_lines_on_the_axis_leave_its_direction_open() {
        let line = [[0.0, 0.0], [0.0, 10.0]];
        assert_eq!(axis_of(&[line, [line[1], line[0]]]), None);
    }
}
