// SPDX-License-Identifier: Apache-2.0
//! Arc records and chain identifiers of a spatial sketch.

use super::super::spatial_sketches;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::spatial_sketches::{
    SpatialArc, SpatialSketchEntity, SpatialSketchGeometryDefinition,
};
use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};
use crate::resolved_features::markers::sketch_input_entities;
use crate::resolved_features::sketch_lists::chain_identifier;
use crate::test_support::history::{bare_lane, history};
use crate::test_support::records::history_feature;
use crate::test_support::sketch_records::sketch_record_head;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;

const RECORD: &str = "sldprt:history:feature#1";
const LANE: &str = "sldprt:feature-input:resolved-features#arc";

const POINTS: [[f64; 3]; 4] = [
    [0.01, 0.0, 0.0],
    [0.0, 0.01, 0.0],
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.01],
];

/// The entities of a sketch of four points and an arc through them, and the chain identifier of the
/// arc. The marker scan does not admit the record at the place `unmarked`; the arc is the fifth.
fn sketch(
    points: [[f64; 3]; 4],
    last_mask: u16,
    sense: i32,
    unmarked: Option<usize>,
) -> (Vec<SpatialSketchEntity>, Option<u32>) {
    let mut payload = 4u32.to_le_bytes().to_vec();
    payload.extend([0; 6]);
    payload.extend(1u32.to_le_bytes());
    let mut records = Vec::new();
    for (index, point) in points.into_iter().enumerate() {
        records.push(payload.len());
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
    push_fields(&mut payload, "u32:1 00*2 u32:24 u32:5");
    let curve = payload.len();
    records.push(curve);
    sketch_record_head(&mut payload);
    push_fields(&mut payload, "00 00 01 00 u32:1 f64:-1.0");
    payload.extend(sense.to_le_bytes());
    payload.extend([2, 0, 3, 0]);
    payload.extend([0; 24]);

    let mut sketch_entities = sketch_input_entities(&payload, LANE);
    let unmarked = unmarked.map(|index| u64::try_from(records[index]).unwrap());
    sketch_entities.retain(|entity| Some(entity.offset()) != unmarked);
    for entity in &mut sketch_entities {
        entity.feature_ref = Some(RECORD.into());
    }
    let identifier = chain_identifier(&payload, curve.try_into().unwrap());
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
        id: mint::<FeatureId>("sldprt:model:feature#1"),
        name: Some("3DSketch1".into()),
        suppressed: false,
        native_ref: RECORD.into(),
        role: Role::SpatialSketch(None),
        references: Vec::new(),
        repeats: None,
    }];
    let mut losses = Vec::new();
    let (_, entities) = spatial_sketches(
        &mut nodes,
        &[history(vec![record])],
        &[lane],
        None,
        &mut losses,
    );
    (entities, identifier)
}

fn arcs(points: [[f64; 3]; 4], last_mask: u16, sense: i32) -> (Vec<SpatialArc>, Option<u32>) {
    let (entities, identifier) = sketch(points, last_mask, sense, None);
    let arcs = entities.iter().filter_map(|entity| {
        let SpatialSketchGeometryDefinition::Arc(arc) = entity.geometry.definition() else {
            return None;
        };
        assert_eq!(entity.endpoint_refs.len(), 2);
        Some(*arc)
    });
    (arcs.collect(), identifier)
}

#[test]
fn an_arc_record_of_a_spatial_sketch_names_a_point_on_its_axis() {
    for (sense, up) in [(1, 1.0), (-1, -1.0)] {
        let (arcs, identifier) = arcs(POINTS, 0x0e, sense);
        let [arc] = arcs[..] else {
            panic!("one arc: {arcs:?}");
        };
        let point = |point: cadmpeg_ir::scalar::FinitePoint3| {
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

/// A point record with the mask `02 00` or `06 00` writes three coordinates.
#[test]
fn a_point_with_mask_bits_clear_is_a_listed_point() {
    for mask in [0x02, 0x06, 0x0a] {
        assert_eq!(arcs(POINTS, mask, 1).0.len(), 1);
    }
}

#[test]
fn points_off_the_circle_state_no_arc() {
    for (index, coordinate) in [(1, 1), (3, 2), (3, 0)] {
        let mut points = POINTS;
        points[index][coordinate] += 0.001;
        assert!(arcs(points, 0x0e, 1).0.is_empty());
    }
}

#[test]
fn a_spatial_sketch_holds_each_listed_point_and_curve() {
    use SpatialSketchGeometryDefinition::{Arc, Point};
    for unmarked in [None, Some(0), Some(2), Some(4)] {
        let (entities, _) = sketch(POINTS, 6, -1, unmarked);
        let points = entities.iter();
        let points = points.filter(|entity| matches!(entity.geometry.definition(), Point { .. }));
        assert_eq!(points.count(), 4);
        let mut curves = entities.iter();
        let curve = curves.find(|entity| matches!(entity.geometry.definition(), Arc(_)));
        assert_eq!(curve.expect("the arc").endpoint_refs.len(), 2);
        let listed = entities.iter();
        let listed = listed.filter(|entity| entity.list_record.is_some());
        let listed = listed.map(|entity| assert!(entity.native_ref.is_none()));
        assert_eq!(listed.count(), usize::from(unmarked.is_some()));
    }
}
