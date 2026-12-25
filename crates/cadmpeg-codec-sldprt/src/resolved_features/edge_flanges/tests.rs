use crate::test_support::history::bare_lane;
use crate::test_support::history::classed_feature;
use crate::test_support::records::{input_class, input_name};

use super::*;
use crate::records::{FeatureInputClass, FeatureInputName};
use crate::test_support::history::history;

const FLANGE: u32 = 1;
const BEND: u32 = 2;
const NEXT: u32 = 3;
const BLOCK_START: usize = 300;
const DATA_CLASS_AT: usize = 600;
const GEOMETRY_CLASS_AT: usize = 800;
const MARK_AT: usize = 1100;
const END: usize = 1400;

fn sheet() -> FeatureHistory {
    history(vec![
        classed_feature("flange", FLANGE, Some(EDGE_FLANGE_CLASS)),
        classed_feature("bend", BEND, Some(BEND_CLASS)),
        classed_feature("next", NEXT, Some("moTemplateFlatPattern_c")),
    ])
}

fn class(name: &str, offset: usize) -> FeatureInputClass {
    input_class(
        &format!("class:{offset}"),
        "lane",
        u64::try_from(offset).unwrap(),
        name,
    )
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
        ..bare_lane("lane")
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
fn a_pick_point_far_from_the_part_states_no_pick_points() {
    let mut lane = lane(1, 1);
    let mut payload = lane.native_payload.to_vec();
    put_f64(&mut payload, GEOMETRY_CLASS_AT + POINTS_AT, 1.0e6);
    lane.native_payload = payload.into();
    assert_eq!(only(&[lane]).picks, None);
}

fn sheet_with_second_bend() -> FeatureHistory {
    let mut history = sheet();
    history
        .features
        .insert(2, classed_feature("second", 4, Some(BEND_CLASS)));
    history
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

/// Reads lanes whose bend children differ: no bend is chosen, and the bend
/// block and pick points stand.
#[track_caller]
fn assert_disputed_children(history: FeatureHistory, lanes: &[FeatureInputLane], bends: &[&str]) {
    let flanges = read(&[history], lanes);
    assert_eq!(flanges[0].bend, None);
    assert_eq!(flanges[0].bends, bends);
    assert!(flanges[0].form.is_some());
    assert!(flanges[0].picks.is_some());
    assert!(flanges[0].children_disagree);
}

#[test]
fn lanes_that_differ_on_child_count_keep_the_shared_bend_block() {
    let history = sheet_with_second_bend();
    let one = lane(1, 1);
    let mut two = lane(1, 1);
    two.names.push(child(4, 200));
    assert_disputed_children(history, &[one, two], &["bend"]);
}

fn child(source: u32, offset: u64) -> FeatureInputName {
    FeatureInputName {
        object_id: ObjectId::from_value(source),
        ..input_name(
            &format!("name:{source}"),
            "lane",
            offset,
            &format!("object-{source}"),
        )
    }
}
