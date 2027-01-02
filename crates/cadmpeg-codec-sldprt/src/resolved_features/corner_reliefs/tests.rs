// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::{FeatureInputName, ObjectId};
use crate::sheet_classes::BEND_CLASS;
use crate::sheet_classes::CORNER_RELIEF_CLASS;
use crate::test_support::history::{bare_lane, classed_feature};
use crate::test_support::records::{input_class, input_name};

const RELIEF: u32 = 1;
const FIRST_BEND: u32 = 2;
const SECOND_BEND: u32 = 3;
const NEXT: u32 = 4;
const CORNER_AT: usize = 40;
const ENDS_AT: usize = 100;
const PARAMETERS_AT: usize = 500;
const END: usize = 700;
/// The offsets of the two bend components in the lane.
const COMPONENTS_AT: [usize; 2] = [160, 320];

fn history() -> FeatureHistory {
    crate::test_support::history::history(vec![
        classed_feature("bend-a", FIRST_BEND, Some(BEND_CLASS)),
        classed_feature("bend-b", SECOND_BEND, Some(BEND_CLASS)),
        classed_feature("relief", RELIEF, Some(CORNER_RELIEF_CLASS)),
        classed_feature("next", NEXT, Some("moTemplateFlatPattern_c")),
    ])
}

fn put(payload: &mut [u8], at: usize, bytes: &[u8]) {
    payload[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put_words(payload: &mut [u8], at: usize, words: &[u32]) {
    for (index, word) in words.iter().enumerate() {
        put(payload, at + 4 * index, &word.to_le_bytes());
    }
}

/// The parameter object of a round relief of 62 bytes after its class name.
fn round_fields(radius: f64) -> Vec<u8> {
    let mut fields = vec![0; 62];
    put_words(&mut fields, 20, &[2]);
    put_words(&mut fields, 30, &[8, 1, 1, 2]);
    put(&mut fields, 54, &radius.to_le_bytes());
    fields
}

/// The parameter object of a square relief of 78 bytes after its class name.
fn square_fields(width: f64) -> Vec<u8> {
    let mut fields = vec![0; 78];
    put_words(&mut fields, 0, &[1]);
    put_words(&mut fields, 38, &[8, 1, 1, 3]);
    put(&mut fields, 62, &width.to_le_bytes());
    fields
}

/// The parameter object of a tear of 46 bytes after its class name.
fn tear_fields() -> Vec<u8> {
    let mut fields = vec![0; 46];
    put_words(&mut fields, 0, &[3]);
    put_words(&mut fields, 22, &[8, 1, 1, 1]);
    fields
}

/// A lane of a corner relief of one corner between two bends, with the
/// parameter object `fields` of `class`.
fn lane(class: &str, fields: &[u8]) -> FeatureInputLane {
    let mut payload = vec![7; END + 100];
    put(&mut payload, CORNER_AT - 2, &1_u16.to_le_bytes());
    put(&mut payload, ENDS_AT - 2, &2_u16.to_le_bytes());
    for (at, bend) in COMPONENTS_AT.into_iter().zip([FIRST_BEND, SECOND_BEND]) {
        put(&mut payload, at, &[0; 93]);
        put(&mut payload, at, &0x802b_u16.to_le_bytes());
        put(&mut payload, at + 2, &2_u16.to_le_bytes());
        put(&mut payload, at + 45, &[0xff; 16]);
        put_words(&mut payload, at + 81, &[20_000, bend, 0x6b2a_0000]);
    }
    let fields_at = PARAMETERS_AT + DECLARATION_PREFIX + class.len();
    put(&mut payload, fields_at, fields);
    let class_at = |name: &str, offset: usize| {
        input_class(
            &format!("class:{offset}"),
            "lane",
            u64::try_from(offset).unwrap(),
            name,
        )
    };
    FeatureInputLane {
        native_payload: payload.into(),
        classes: vec![
            class_at(CORNER_CLASS, CORNER_AT),
            class_at(BEND_END_CLASS, ENDS_AT),
            class_at(class, PARAMETERS_AT),
        ],
        names: [(RELIEF, 0), (NEXT, END)]
            .into_iter()
            .map(|(source, offset)| FeatureInputName {
                object_id: ObjectId::from_value(source),
                ..input_name(
                    &format!("name:{source}"),
                    "lane",
                    u64::try_from(offset).unwrap(),
                    &format!("object-{source}"),
                )
            })
            .collect(),
        ..bare_lane("lane")
    }
}

fn changed(lane: &FeatureInputLane, at: usize, bytes: &[u8]) -> FeatureInputLane {
    let mut lane = lane.clone();
    let mut payload = lane.native_payload.to_vec();
    put(&mut payload, at, bytes);
    lane.native_payload = payload.into();
    lane
}

fn only(lanes: &[FeatureInputLane]) -> CornerRelief {
    let mut reliefs = read(
        &[history()],
        lanes,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert_eq!(reliefs.len(), 1);
    reliefs.remove(0)
}

fn both() -> [String; 2] {
    ["bend-a".to_owned(), "bend-b".to_owned()]
}

#[test]
fn a_round_relief_states_its_radius_and_the_two_bends_of_its_corner() {
    let relief = only(&[lane(ROUND_CLASS, &round_fields(0.0035))]);
    assert_eq!(relief.feature, "relief");
    assert_eq!(relief.cut, Some(Cut::Round(0.0035)));
    assert_eq!(relief.bends, Some(both()));
}

#[test]
fn the_longer_round_form_holds_its_words_and_radius_two_bytes_later() {
    let mut fields = round_fields(0.0035);
    fields.splice(24..24, [0, 0]);
    let relief = only(&[lane(ROUND_CLASS, &fields)]);
    assert_eq!(relief.cut, Some(Cut::Round(0.0035)));
}

#[test]
fn a_square_relief_states_its_width_and_a_tear_no_size() {
    let square = only(&[lane(SQUARE_CLASS, &square_fields(0.006))]);
    assert_eq!(square.cut, Some(Cut::Square(0.006)));
    let tear = only(&[lane(TEAR_CLASS, &tear_fields())]);
    assert_eq!(tear.cut, Some(Cut::Tear));
    assert_eq!(tear.bends, Some(both()));
}

#[test]
fn a_shape_code_or_a_size_outside_the_form_states_no_cut() {
    let stated = lane(ROUND_CLASS, &round_fields(0.0035));
    let fields_at = PARAMETERS_AT + DECLARATION_PREFIX + ROUND_CLASS.len();
    for (at, bytes) in [
        (fields_at, 1_u32.to_le_bytes().to_vec()),
        (fields_at + 42, 3_u32.to_le_bytes().to_vec()),
        (fields_at + 54, 0.0_f64.to_le_bytes().to_vec()),
        (fields_at + 54, f64::NAN.to_le_bytes().to_vec()),
    ] {
        let relief = only(&[changed(&stated, at, &bytes)]);
        assert_eq!(relief.cut, None);
        assert_eq!(relief.bends, Some(both()));
    }
}

#[test]
fn two_corners_state_nothing() {
    let stated = lane(ROUND_CLASS, &round_fields(0.0035));
    let relief = only(&[changed(&stated, CORNER_AT - 2, &2_u16.to_le_bytes())]);
    assert_eq!((relief.cut, relief.bends), (None, None));
}

#[test]
fn ends_that_name_one_bend_or_no_bend_state_no_corner() {
    let stated = lane(ROUND_CLASS, &round_fields(0.0035));
    for source in [FIRST_BEND, NEXT, 99] {
        let relief = only(&[changed(
            &stated,
            COMPONENTS_AT[1] + 85,
            &source.to_le_bytes(),
        )]);
        assert_eq!(relief.cut, Some(Cut::Round(0.0035)));
        assert_eq!(relief.bends, None);
    }
}

#[test]
fn a_face_component_names_no_bend() {
    let stated = lane(ROUND_CLASS, &round_fields(0.0035));
    let relief = only(&[changed(
        &stated,
        COMPONENTS_AT[1] + 11,
        &104_u32.to_le_bytes(),
    )]);
    assert_eq!(relief.bends, None);
}

#[test]
fn lanes_that_differ_in_a_value_do_not_state_it() {
    let relief = only(&[
        lane(ROUND_CLASS, &round_fields(0.0035)),
        lane(ROUND_CLASS, &round_fields(0.004)),
    ]);
    assert_eq!(relief.cut, None);
    assert_eq!(relief.bends, Some(both()));
}

#[test]
fn a_lane_that_gives_no_cut_leaves_the_cut_that_the_others_give() {
    let stated = lane(ROUND_CLASS, &round_fields(0.0035));
    let fields_at = PARAMETERS_AT + DECLARATION_PREFIX + ROUND_CLASS.len();
    let silent = changed(&stated, fields_at, &1_u32.to_le_bytes());
    let cut = only(std::slice::from_ref(&stated)).cut;
    assert!(cut.is_some());
    assert_eq!(only(&[stated, silent]).cut, cut);
}
