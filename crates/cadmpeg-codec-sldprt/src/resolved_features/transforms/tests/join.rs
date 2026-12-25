//! Unique-translation profile join tests.

use super::marker;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::{SketchInputKind, SketchInputLink};
use crate::resolved_features::relation_loci::unique_linked_endpoint_locus;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

#[test]
fn coordinate_less_point_handle_selects_one_shared_endpoint() {
    const EPS_ENDPOINT_QUANTIZATION: f64 = 1.0e-8;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let first_id = mint::<SketchEntityId>("synthetic:test:id#first");
    let second_id = mint::<SketchEntityId>("synthetic:test:id#second");
    let first = SketchEntity::new(
        first_id.clone(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(1.0, 0.0),
        })
        .unwrap(),
    );
    let second = SketchEntity::new(
        second_id.clone(),
        sketch,
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(1.0, 0.0),
            end: Point2::new(1.0, 1.0),
        })
        .unwrap(),
    );
    let mut first_marker = marker("first-marker", Some([0.0, 0.0]));
    first_marker.reclassify(SketchInputKind::LineOrCircle);
    let mut second_marker = marker("second-marker", Some([0.0, 0.0]));
    second_marker.reclassify(SketchInputKind::LineOrCircle);
    let mut point = marker("point", None);
    point.links = crate::records::SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 1,
                entity_ref: first_marker.id().to_string(),
            },
            SketchInputLink {
                local_id: 2,
                entity_ref: second_marker.id().to_string(),
            },
        ],
    );
    let markers = HashMap::from([
        (first_marker.id(), &first_marker),
        (second_marker.id(), &second_marker),
        (point.id(), &point),
    ]);
    let loci = HashMap::from([
        (
            first_marker.id().to_string(),
            vec![SketchLocus::Entity(first_id.clone())],
        ),
        (
            second_marker.id().to_string(),
            vec![SketchLocus::Entity(second_id.clone())],
        ),
    ]);
    let entities = HashMap::from([(first.id(), &first), (second.id(), &second)]);

    assert_eq!(
        unique_linked_endpoint_locus(
            &ctx,
            &point,
            &markers,
            &loci,
            &entities,
            EPS_ENDPOINT_QUANTIZATION,
            &mut HashMap::new(),
        )
        .unwrap(),
        Some(SketchLocus::End(first_id))
    );

    let mut ambiguous = second;
    ambiguous.geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
        start: Point2::new(0.0, 0.0),
        end: Point2::new(1.0, 0.0),
    })
    .unwrap();
    let entities = HashMap::from([(first.id(), &first), (ambiguous.id(), &ambiguous)]);
    assert_eq!(
        unique_linked_endpoint_locus(
            &ctx,
            &point,
            &markers,
            &loci,
            &entities,
            EPS_ENDPOINT_QUANTIZATION,
            &mut HashMap::new(),
        )
        .unwrap(),
        None
    );
}
