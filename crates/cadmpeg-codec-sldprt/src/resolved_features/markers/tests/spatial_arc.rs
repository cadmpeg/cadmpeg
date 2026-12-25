// SPDX-License-Identifier: Apache-2.0
//! Arc records and chain identifiers of a spatial sketch.

use super::super::spatial_sketches;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::spatial_sketches::{SpatialArc, SpatialSketchGeometryDefinition};
use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};
use crate::resolved_features::markers::sketch_input_entities;
use crate::resolved_features::sketch_lists::chain_identifier;
use crate::test_support::history::{bare_lane, history};
use crate::test_support::records::history_feature;
use crate::test_support::sketch_records::sketch_record_head;
use cadmpeg_ir::design::ids::FeatureId;

const RECORD: &str = "sldprt:history:feature#1";
const LANE: &str = "sldprt:feature-input:resolved-features#arc";

/// The points of the sketch, in metres: the ends of the arc, its center and
/// the point one radius from the center along its normal.
const POINTS: [[f64; 3]; 4] = [
    [0.01, 0.0, 0.0],
    [0.0, 0.01, 0.0],
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.01],
];

/// The entities of a spatial sketch whose point records hold `points`, the
/// last with the coordinate mask `last_mask`, and whose one curve record is an
/// arc with the sense word `sense` and the chain identifier 24.
fn arcs(points: [[f64; 3]; 4], last_mask: u16, sense: i32) -> (Vec<SpatialArc>, Option<u32>) {
    let mut payload = 4u32.to_le_bytes().to_vec();
    payload.extend([0; 6]);
    payload.extend(1u32.to_le_bytes());
    for (index, point) in points.into_iter().enumerate() {
        sketch_record_head(&mut payload);
        let mask = if index == 3 { last_mask } else { 0x0e };
        payload.extend(mask.to_le_bytes());
        for value in point {
            payload.extend(value.to_le_bytes());
        }
        if index < 3 {
            payload.extend(u32::try_from(index + 2).unwrap().to_le_bytes());
        }
    }
    payload.extend(1u32.to_le_bytes());
    payload.extend([0; 2]);
    payload.extend(24u32.to_le_bytes());
    payload.extend(5u32.to_le_bytes());
    let curve = u64::try_from(payload.len()).unwrap();
    sketch_record_head(&mut payload);
    payload.extend([0, 0, 1, 0]);
    payload.extend(1u32.to_le_bytes());
    payload.extend((-1.0f64).to_le_bytes());
    payload.extend(sense.to_le_bytes());
    payload.extend([2, 0, 3, 0]);
    payload.extend([0; 24]);

    let mut sketch_entities = sketch_input_entities(&payload, LANE);
    for entity in &mut sketch_entities {
        entity.feature_ref = Some(RECORD.into());
    }
    let identifier = chain_identifier(&payload, curve);
    let lane = FeatureInputLane {
        native_payload: payload.into(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: LANE.into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(1),
            value: "3DSketch1".into(),
        }],
        sketch_entities,
        ..bare_lane(LANE)
    };
    let record = history_feature(
        RECORD,
        "3DSketch1",
        "3DSketch1",
        Some("mo3DProfileFeature_c"),
    );
    let mut nodes = [Node {
        id: FeatureId::mint("sldprt:model:feature#1").unwrap(),
        name: Some("3DSketch1".into()),
        suppressed: false,
        native_ref: RECORD.into(),
        role: Role::SpatialSketch(None),
        references: Vec::new(),
        repeats: None,
    }];
    let (_, entities) = spatial_sketches(&mut nodes, &[history(vec![record])], &[lane], None);
    let arcs = entities.iter().filter_map(|entity| {
        let SpatialSketchGeometryDefinition::Arc(arc) = entity.geometry.definition() else {
            return None;
        };
        assert_eq!(entity.endpoint_refs.len(), 2);
        Some(*arc)
    });
    (arcs.collect(), identifier)
}

/// The point one radius from the center states the normal about which the arc
/// turns counterclockwise with sense `1`, and clockwise with sense `-1`.
#[test]
fn an_arc_record_of_a_spatial_sketch_names_a_point_on_its_axis() {
    for (sense, up) in [(1, 1.0), (-1, -1.0)] {
        let (arcs, identifier) = arcs(POINTS, 0x0e, sense);
        let [arc] = arcs[..] else {
            panic!("one arc: {arcs:?}");
        };
        let point = |point: cadmpeg_ir::units::FinitePoint3| {
            let point = point.get();
            [point.x, point.y, point.z]
        };
        assert_eq!(point(arc.start), [10.0, 0.0, 0.0]);
        assert_eq!(point(arc.end), [0.0, 10.0, 0.0]);
        assert_eq!(point(arc.center), [0.0, 0.0, 0.0]);
        assert_eq!([arc.normal.x, arc.normal.y, arc.normal.z], [0.0, 0.0, up]);
        assert_eq!(identifier, Some(24));
    }
}

/// A point record with the mask `06 00` writes three coordinates.
#[test]
fn a_point_with_the_mask_six_is_a_listed_point() {
    assert_eq!(arcs(POINTS, 0x06, 1).0.len(), 1);
}

/// Points that lie on no circle about the axis state no arc.
#[test]
fn points_off_the_circle_state_no_arc() {
    for (index, coordinate) in [(1, 1), (3, 2), (3, 0)] {
        let mut points = POINTS;
        points[index][coordinate] += 0.001;
        assert!(arcs(points, 0x0e, 1).0.is_empty());
    }
}
