// SPDX-License-Identifier: Apache-2.0
//! The section circle of a circular extrusion.

use super::super::holes::sweep::circular_sweep_geometry;
use crate::container::ContainerScan;
use crate::decode::section::SectionGeometry;
use crate::vecmath::dot;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::analytic::CylinderSurface;

const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;

pub(super) fn resolved_circular_extrusion_profile(
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    transform: &crate::placement::FeatureSectionTransform,
    feature_id: u32,
    sketch_id: &SketchId,
) -> Option<([f64; 2], f64)> {
    if let Some(section) = source_carriers.section(sketch_id) {
        if let [profile] = section.profiles.as_slice() {
            if let [entity_use] = profile.as_slice() {
                if let Some(SectionGeometry::Circle { center, radius }) = section
                    .curve(&entity_use.entity)
                    .map(|curve| &curve.stored.geometry)
                {
                    return Some(([center.u, center.v], radius.get()));
                }
            }
        }
    }
    let sweep = circular_sweep_geometry(scan, feature_id)?;
    if sweep
        .section_definition_id
        .is_some_and(|definition_id| definition_id != transform.definition_id)
    {
        return None;
    }
    circular_section_profile_from_cylinder(transform, &sweep.geometry)
}

pub(in super::super) fn circular_section_profile_from_cylinder(
    transform: &crate::placement::FeatureSectionTransform,
    geometry: &CylinderSurface,
) -> Option<([f64; 2], f64)> {
    let origin = geometry.origin().get();
    let axis = geometry.frame().axis().as_raw();
    let radius = geometry.radius().get();
    (dot([axis.x, axis.y, axis.z], transform.normal()).abs() >= 1.0 - EPS_AXIS_ALIGNMENT)
        .then_some(())?;
    let delta = [
        origin.x - transform.origin()[0],
        origin.y - transform.origin()[1],
        origin.z - transform.origin()[2],
    ];
    Some((
        [
            dot(delta, transform.u_axis()),
            dot(delta, transform.v_axis()),
        ],
        radius,
    ))
}

#[cfg(test)]
mod tests {
    use crate::decode::section::test_support::{carriers, entity, forward, section};
    use crate::decode::section::{SectionCurve, SectionGeometry};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn circular_extrusion_profile_uses_the_stored_section_geometry() {
        let sketch_id = mint::<SketchId>("creo:test:sketch#1");
        let entity_id = mint::<SketchEntityId>("creo:test:sketch_entity#1");
        let stored = entity(
            &entity_id,
            SectionGeometry::circle(
                Point2::new(1.0, 0.0),
                cadmpeg_ir::scalar::Length::new(2.0).expect("finite radius"),
            )
            .expect("source circle"),
        );
        let mut inches = section(&sketch_id, Vec::new(), vec![vec![forward(&entity_id)]]);
        inches.curves.push(
            SectionCurve::read(stored, cadmpeg_ir::scalar::PositiveReal::new(25.4))
                .expect("millimetre reading"),
        );
        let carriers = carriers(inches);
        let scan = crate::test_support::empty_container_scan();
        let transform = crate::placement::FeatureSectionTransform::new(
            1,
            Some(1),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section transform");
        assert_eq!(
            super::resolved_circular_extrusion_profile(&scan, &carriers, &transform, 1, &sketch_id),
            Some(([1.0, 0.0], 2.0))
        );
    }
}
