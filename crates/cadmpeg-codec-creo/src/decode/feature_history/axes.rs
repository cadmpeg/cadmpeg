// SPDX-License-Identifier: Apache-2.0
//! Revolution axes, section profile refs, and geometry-generator features.

use super::super::sketch::coordinates::resolved_section_points;
use super::super::sketch::intersect::section_point_in_model;
use super::super::uniqueness::{exactly_one, unique_feature_profile_definition};
use crate::container::ContainerScan;
use crate::decode::operation::{Profile, RevolutionAxis};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::vecmath::normalize;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{parallel, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3, UnitVector3};
use std::collections::{BTreeMap, BTreeSet};

const EPS_FULL_TURN: f64 = 1.0e-12;
const EPS_DIRECTION_COMPONENT: f64 = 1.0e-12;
/// The sine of the angle whose cosine is `1 - 1e-10`.
const AXIS_ALIGNMENT_SINE: f64 = 1.414_213_562_337_74e-5;
const EPS_AXIS_OFFSET: f64 = 1.0e-9;

pub(in super::super) fn resolved_revolution_axis(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
) -> Result<Option<RevolutionAxis>, cadmpeg_core::CodecError> {
    let Some(segments) = definition
        .variables
        .as_ref()
        .and(definition.segments.as_ref())
        .filter(|segments| segments.is_complete())
    else {
        return Ok(None);
    };
    let points = resolved_section_points(ctx, definition)?;
    let mut candidates = segments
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
            if start[0] != 0.0 || end[0] != 0.0 || start == end {
                return None;
            }
            let start = section_point_in_model(transform, *start);
            let end = section_point_in_model(transform, *end);
            let direction = normalize(std::array::from_fn(|axis| end[axis] - start[axis]))?;
            Some(RevolutionAxis {
                origin: FinitePoint3::new(Point3::from(start))?,
                direction: NonzeroVector3::new(Vector3::from(direction))?,
            })
        });
    let Some(axis) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() {
        return Ok(None);
    }
    Ok(Some(axis))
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
        let mut surfaces = ir.geometry.surfaces.iter().filter(|surface| {
            crate::identity::matches_numbered_identity(
                surface.id.as_str(),
                "creo:visibgeom:surface#",
                row.id,
            )
        });
        let surface = surfaces.next().filter(|_| surfaces.next().is_none())?;
        let SurfaceGeometry::Solved(surface) = source_carriers.surface_geometry(surface) else {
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

#[cfg(test)]
mod full_turn_carrier_tests {
    use super::full_turn_revolution_carrier_axis;
    use crate::test_support::surface_row;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveAngle;

    #[derive(Clone, Copy)]
    enum ExtraCarrier {
        None,
        Plane,
        Sphere,
    }

    fn fixture(
        extra: ExtraCarrier,
    ) -> (
        crate::container::ContainerScan<'static>,
        CadIr,
        PositiveAngle,
    ) {
        let mut scan = crate::test_support::empty_container_scan();
        let mut ir = CadIr::empty();
        let mut add = |id, kind, geometry| {
            scan.surfaces.rows.push(surface_row(
                id,
                kind,
                7,
                usize::try_from(id).expect("fixture index fits usize"),
            ));
            ir.geometry.surfaces.push(Surface {
                id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("surface ID"),
                geometry: SurfaceGeometry::Solved(geometry),
                source_object: None,
            });
        };
        add(
            31,
            crate::surface::SurfaceKind::Cylinder,
            SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(2.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("cylinder fixture"),
            ),
        );
        match extra {
            ExtraCarrier::None => {}
            ExtraCarrier::Plane => add(
                32,
                crate::surface::SurfaceKind::Plane,
                crate::test_support::plane_geometry(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                ),
            ),
            ExtraCarrier::Sphere => add(
                32,
                crate::surface::SurfaceKind::TorusOrSphere,
                SolvedSurfaceGeometry::Sphere(
                    cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                        Point3::new(2.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                        1.0,
                    )
                    .expect("sphere fixture"),
                ),
            ),
        }
        let extent = PositiveAngle::new(std::f64::consts::TAU).expect("full-turn extent");
        (scan, ir, extent)
    }

    fn assert_axis_resolves(extra: ExtraCarrier) {
        let (scan, ir, extent) = fixture(extra);
        let source_carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        assert!(
            full_turn_revolution_carrier_axis(&scan, &ir, &source_carriers, 7, Some(extent))
                .is_some()
        );
    }

    #[test]
    fn full_turn_carrier_axis_resolves_from_a_cylinder() {
        assert_axis_resolves(ExtraCarrier::None);
    }

    #[test]
    fn full_turn_carrier_axis_resolves_with_a_perpendicular_plane() {
        assert_axis_resolves(ExtraCarrier::Plane);
    }

    #[test]
    fn full_turn_carrier_axis_resolves_with_a_coaxial_sphere() {
        assert_axis_resolves(ExtraCarrier::Sphere);
    }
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
    if let Some(axis) = resolved_revolution_axis(ctx, definition, transform)? {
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
        Some((definition, transform)) => revolution_axis_for_transfer(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            (definition, transform),
            extent,
        )?,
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
    for row in &scan.surfaces.rows {
        if row.feature_id == 0 {
            continue;
        }
        let generator = match generators.entry(row.feature_id) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(GeometryGeneratorFeature {
                    feature_id: row.feature_id,
                    offset: row.offset,
                    surface_ids: Vec::new(),
                    curve_ids: Vec::new(),
                })
            }
        };
        generator.offset = generator.offset.min(row.offset);
        generator.surface_ids.push(row.id);
    }
    for row in &scan.curves.topology_rows {
        if row.feature_id == 0 {
            continue;
        }
        let generator = match generators.entry(row.feature_id) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(GeometryGeneratorFeature {
                    feature_id: row.feature_id,
                    offset: row.offset,
                    surface_ids: Vec::new(),
                    curve_ids: Vec::new(),
                })
            }
        };
        generator.offset = generator.offset.min(row.offset);
        generator.curve_ids.push(row.id);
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

/// Return the feature identities that the scan can emit.
///
/// A generated face or edge can name a row-backed producer later in source
/// order, so derive the complete identity set before building selections.
pub(in super::super) fn model_feature_ids(
    scan: &ContainerScan,
) -> Result<BTreeSet<IrFeatureId>, CodecError> {
    let mut ids = BTreeSet::new();
    let mut numeric_ids = BTreeSet::new();
    for feature_id in scan
        .features
        .operations
        .iter()
        .map(|operation| operation.feature_id)
        .chain(scan.features.rows.iter().map(|row| row.feature_id))
        .chain(scan.planes.datums.iter().map(|datum| datum.feature_id))
        .chain(
            geometry_generator_features(scan)
                .into_iter()
                .map(|generator| generator.feature_id),
        )
    {
        if numeric_ids.contains(&feature_id) {
            continue;
        }
        numeric_ids.insert(feature_id);
        let text = format!("creo:model:feature#{feature_id}");
        let id = IrFeatureId::mint(text)
            .map_err(|_| CodecError::Malformed("constructed Creo feature ID is invalid".into()))?;
        ids.insert(id);
    }
    Ok(ids)
}
