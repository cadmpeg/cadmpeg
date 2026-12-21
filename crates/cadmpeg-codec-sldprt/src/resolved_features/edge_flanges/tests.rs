use std::collections::BTreeMap;

use super::*;
use crate::records::{FeatureInputClass, FeatureInputName, FeatureSource};

const FLANGE: u32 = 1;
const BEND: u32 = 2;
const NEXT: u32 = 3;
const BLOCK_START: usize = 300;
const DATA_CLASS_AT: usize = 600;
const GEOMETRY_CLASS_AT: usize = 800;
const MARK_AT: usize = 1100;
const END: usize = 1400;

fn feature(id: &str, source: u32, class: Option<&str>) -> Feature {
    Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: id.into(),
        kind: "Feature".into(),
        input_class: class.map(Into::into),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn history(features: Vec<Feature>) -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }
}

fn sheet() -> FeatureHistory {
    history(vec![
        feature("flange", FLANGE, Some(EDGE_FLANGE_CLASS)),
        feature("bend", BEND, Some(BEND_CLASS)),
        feature("next", NEXT, Some("moTemplateFlatPattern_c")),
    ])
}

fn class(name: &str, offset: usize) -> FeatureInputClass {
    FeatureInputClass {
        id: format!("class:{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset: u64::try_from(offset).unwrap(),
        name: name.into(),
    }
}

fn put_f64(payload: &mut [u8], at: usize, value: f64) {
    payload[at..at + F64_BYTES].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(payload: &mut [u8], at: usize, value: u32) {
    payload[at..at + WORD_BYTES].copy_from_slice(&value.to_le_bytes());
}

/// The u32 words that a written bend block clears.
const BLOCK_WORD_COUNT: usize = 16;

/// Write a bend block with the stated angle, length and words; the other
/// words are zero.
fn put_block(payload: &mut [u8], at: usize, angle: f64, length: f64, words: &[(usize, u32)]) {
    let words_at = at + BLOCK_WORDS_AT;
    payload[words_at..words_at + BLOCK_WORD_COUNT * WORD_BYTES].fill(0);
    put_f64(payload, at + BLOCK_ANGLE_AT, angle);
    put_f64(payload, at + BLOCK_CONSTANT_AT, BLOCK_CONSTANT);
    put_f64(payload, at + BLOCK_LENGTH_AT, length);
    put_f64(payload, at + BLOCK_REPEAT_AT, length);
    for &(index, word) in words {
        put_u32(payload, at + BLOCK_WORDS_AT + index * WORD_BYTES, word);
    }
}

fn put_mark(payload: &mut [u8], at: usize) {
    payload[at..at + REFERENCE_MARK.len()].copy_from_slice(&REFERENCE_MARK);
}

/// A lane of an edge flange, a bend child and a following object, with one
/// bend block of the given position and datum words and one edge record.
fn lane(position: u32, datum: u32) -> FeatureInputLane {
    let mut payload = vec![7; END + 200];
    put_block(
        &mut payload,
        BLOCK_START,
        1.25,
        0.002,
        &[(0, 1), (POSITION_WORD, position), (DATUM_WORD, datum)],
    );
    let points = [
        [0.05, 0.0545, 0.002],
        [0.05, 0.06, 0.0018],
        [0.05, 0.06, 0.002],
    ];
    for (index, point) in points.iter().enumerate() {
        for (axis, value) in point.iter().enumerate() {
            put_f64(
                &mut payload,
                GEOMETRY_CLASS_AT + POINTS_AT + index * POINT_BYTES + axis * F64_BYTES,
                *value,
            );
        }
    }
    put_mark(&mut payload, MARK_AT);
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: vec![
            class(EDGE_DATA_CLASS, DATA_CLASS_AT),
            class(EDGE_GEOMETRY_CLASS, GEOMETRY_CLASS_AT),
        ],
        names: [
            (FLANGE, 0_u64),
            (BEND, 100),
            (NEXT, u64::try_from(END).unwrap()),
        ]
        .iter()
        .map(|&(source, offset)| FeatureInputName {
            id: format!("name:{source}"),
            parent: "lane".into(),
            ordinal: 0,
            offset,
            object_id: ObjectId::from_value(source),
            value: format!("object-{source}"),
        })
        .collect(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn only(lanes: &[FeatureInputLane]) -> EdgeFlange {
    let mut flanges = read(&[sheet()], lanes);
    assert_eq!(flanges.len(), 1);
    flanges.remove(0)
}

#[test]
fn an_edge_flange_states_its_bend_form_and_pick_points() {
    let flange = only(&[lane(1, 1)]);
    assert_eq!(flange.feature, "flange");
    assert_eq!(flange.source, Some(FLANGE));
    assert_eq!(flange.bend.as_deref(), Some("bend"));
    assert_eq!(flange.bends, ["bend"]);
    assert_eq!(
        flange.form,
        Some(Form {
            position: Some(Position::MaterialInside),
            datum: Some(Datum::OuterSharp),
        })
    );
    let picks = flange.picks.expect("one edge record");
    assert_eq!(picks.faces[0], [0.05, 0.0545, 0.002]);
    assert_eq!(picks.faces[1], [0.05, 0.06, 0.0018]);
    assert_eq!(picks.edge, [0.05, 0.06, 0.002]);
}

#[test]
fn the_position_and_datum_words_select_their_forms() {
    let outside_inner = only(&[lane(2, 0)]).form.expect("a bend block");
    assert_eq!(outside_inner.position, Some(Position::MaterialOutside));
    assert_eq!(outside_inner.datum, Some(Datum::InnerSharp));
}

#[test]
fn a_word_outside_the_stated_values_states_nothing() {
    let form = only(&[lane(7, 3)]).form.expect("a bend block");
    assert_eq!(form.position, None);
    assert_eq!(form.datum, None);
}

#[test]
fn two_bend_blocks_state_no_form() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    put_block(&mut payload, BLOCK_START + 400, 1.0, 0.002, &[(0, 1)]);
    lane.native_payload = payload.into();
    assert_eq!(only(&[lane]).form, None);
}

#[test]
fn a_length_that_its_repeat_differs_from_is_no_bend_block() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    put_f64(&mut payload, BLOCK_START + BLOCK_REPEAT_AT, 0.003);
    lane.native_payload = payload.into();
    assert_eq!(only(&[lane]).form, None);
}

#[test]
fn a_second_edge_reference_states_no_pick_points() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    put_mark(&mut payload, MARK_AT + 100);
    lane.native_payload = payload.into();
    let flange = only(&[lane]);
    assert_eq!(flange.picks, None);
    assert!(flange.form.is_some());
}

#[test]
fn an_edge_record_without_its_geometry_class_states_no_pick_points() {
    let mut lane = lane(1, 1);
    lane.classes.pop();
    assert_eq!(only(&[lane]).picks, None);
}

#[test]
fn a_pick_point_far_from_the_part_states_no_pick_points() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    put_f64(&mut payload, GEOMETRY_CLASS_AT + POINTS_AT, 1.0e6);
    lane.native_payload = payload.into();
    assert_eq!(only(&[lane]).picks, None);
}

#[test]
fn a_flange_with_two_bend_children_names_none() {
    let mut history = sheet();
    history
        .features
        .insert(2, feature("second", 4, Some(BEND_CLASS)));
    let mut lane = lane(1, 1);
    lane.names.push(FeatureInputName {
        id: "name:4".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 200,
        object_id: ObjectId::from_value(4),
        value: "object-4".into(),
    });
    let flanges = read(&[history], &[lane]);
    assert_eq!(flanges[0].bend, None);
    assert_eq!(flanges[0].bends, ["bend", "second"]);
    assert!(flanges[0].form.is_some());
}

#[test]
fn a_bend_after_the_next_object_is_not_a_child() {
    let mut history = sheet();
    history.features.push(feature("later", 5, Some(BEND_CLASS)));
    let mut lane = lane(1, 1);
    lane.names.push(FeatureInputName {
        id: "name:5".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: u64::try_from(END).unwrap() + 50,
        object_id: ObjectId::from_value(5),
        value: "object-5".into(),
    });
    let flanges = read(&[history], &[lane]);
    assert_eq!(flanges[0].bends, ["bend"]);
    assert_eq!(flanges[0].bend.as_deref(), Some("bend"));
}

#[test]
fn lanes_that_disagree_on_the_bend_block_keep_the_shared_child_and_the_picks() {
    let flange = only(&[lane(1, 1), lane(2, 1)]);
    assert_eq!(flange.form, None);
    assert!(flange.picks.is_some());
    assert_eq!(flange.bend.as_deref(), Some("bend"));
    assert_eq!(flange.bends, ["bend"]);
    assert!(!flange.children_disagree);
}

#[test]
fn lanes_that_differ_on_child_count_keep_the_shared_bend_block() {
    let mut history = sheet();
    history
        .features
        .insert(2, feature("second", 4, Some(BEND_CLASS)));
    let one = lane(1, 1);
    let mut two = lane(1, 1);
    two.names.push(child(4, 200));
    let flanges = read(&[history], &[one, two]);
    assert_eq!(flanges[0].bend, None);
    assert_eq!(flanges[0].bends, ["bend"]);
    assert!(flanges[0].form.is_some());
    assert!(flanges[0].picks.is_some());
    assert!(flanges[0].children_disagree);
}

fn child(source: u32, offset: u64) -> FeatureInputName {
    FeatureInputName {
        id: format!("name:{source}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::from_value(source),
        value: format!("object-{source}"),
    }
}

#[test]
fn lanes_that_name_different_children_keep_the_bend_block() {
    let mut history = sheet();
    history
        .features
        .insert(2, feature("second", 4, Some(BEND_CLASS)));
    let mut two = lane(1, 1);
    two.names.push(child(4, 200));
    let mut none = lane(1, 1);
    none.names
        .retain(|name| name.object_id.and_then(ObjectId::value) != Some(BEND));
    let flanges = read(&[history], &[two, none]);
    assert_eq!(flanges[0].bend, None);
    assert!(flanges[0].bends.is_empty());
    assert!(flanges[0].form.is_some());
    assert!(flanges[0].picks.is_some());
    assert!(flanges[0].children_disagree);
}

#[test]
fn lanes_that_share_one_child_keep_that_child_and_the_bend_block() {
    let mut history = sheet();
    history
        .features
        .insert(2, feature("second", 4, Some(BEND_CLASS)));
    history
        .features
        .insert(3, feature("third", 6, Some(BEND_CLASS)));
    let mut first = lane(1, 1);
    first.names.push(child(4, 200));
    let mut second = lane(1, 1);
    second.names.push(child(6, 200));
    let flanges = read(&[history], &[first, second]);
    assert_eq!(flanges[0].bend, None);
    assert_eq!(flanges[0].bends, ["bend"]);
    assert!(flanges[0].form.is_some());
    assert!(flanges[0].picks.is_some());
    assert!(flanges[0].children_disagree);
}

#[test]
fn a_bend_block_after_the_next_object_is_not_read() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    payload[BLOCK_START..BLOCK_START + BLOCK_WORDS_AT + 40].fill(7);
    put_block(&mut payload, END + 20, 1.0, 0.002, &[(0, 1)]);
    lane.native_payload = payload.into();
    assert_eq!(only(&[lane]).form, None);
}
