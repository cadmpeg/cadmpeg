// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::math::Point2;

use super::{block_instance, block_inventory, projection};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::sketch::{block_curve_offsets, block_definition_curves, PmDcSketchEntityKind};

#[test]
fn a_block_instance_places_the_splines_of_its_definition() {
    let mut inventory = block_inventory();
    let mut entities = crate::test_support::sketch_curves::open_cubic_entities();
    for (entity, ordinal) in entities.iter_mut().zip([30, 31, 32]) {
        entity.identity.segment_token = cadmpeg_ir::identity_key!("segment");
        entity.identity.record_ordinal = ordinal;
        entity.edit(|record| {
            record.sketch = PmDcReference::new(41, true).expect("definition reference");
            if let PmDcSketchEntityKind::Spline { data } = &mut record.kind {
                let (marker, metadata, _) = data.points.clone().into_parts();
                let ends = [31, 32].map(PmDcReference::from_packed).to_vec();
                data.points = PmDcReferenceList::new(marker, metadata, ends).expect("end points");
            }
        });
    }
    inventory.entities.extend(entities);
    let projected = projection(&inventory);
    let spline = projected
        .reads
        .entities
        .iter()
        .find(|entity| entity.id.as_str() == "inventor:design:sketch-entity#segment-9-32")
        .expect("placed spline");
    let Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Nurbs(curve)) =
        spline.curve.planar.as_ref()
    else {
        panic!("spline geometry");
    };
    // The pole (0, 2) after a quarter turn and 5 cm along the u axis.
    assert_eq!(curve.control_points()[1].get(), Point2::new(30.0, 0.0));
    assert_eq!(
        spline.endpoint_refs,
        [
            "inventor:pmdc:sketch-entity#segment-30",
            "inventor:pmdc:sketch-entity#segment-31"
        ]
    );
    let instance = block_instance(9, [0x010a, 0x00d3], &[5.0, 0.0]);
    let curves = block_definition_curves(&instance, &inventory.entities);
    assert_eq!(block_curve_offsets(&curves), None);
}
