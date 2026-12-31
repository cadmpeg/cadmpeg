use std::f64::consts::TAU;
use std::sync::Arc;

use super::{walked_circular, WalkedPatterns};
use crate::carchive::reader::{ParameterRecord, V};
use crate::carchive::PatternSeeds;

fn parameter(class: &str, name: &str, value: f64) -> ParameterRecord {
    ParameterRecord {
        class: Arc::from(class),
        holder: None,
        name: V::Str(name.to_owned()),
        value,
        at: 0,
        value_at: 0,
        object_id: None,
    }
}

fn pattern(name: &str, angle: f64) -> PatternSeeds {
    PatternSeeds {
        at: 0,
        pattern: Some(name.to_owned()),
        seeds: vec![Some("Cut-Extrude2".to_owned())],
        parameters: vec![
            parameter("moIntegerParameter_c", "D1", 4.0),
            parameter("moIntegerParameter_c", "D4", 0.0),
            parameter("moAngleParameter_c", "D5", 0.25),
            parameter("moAngleParameter_c", "D3", angle),
        ],
        axis: Some(([0.001, 0.0, 0.0005, 0.0, 0.0, 1.0, 0.0], 1)),
        body_sources: None,
        axis_line: false,
        axis_reference: None,
        axis_entity: None,
        directions: [None, None],
        body_carrier: None,
        mirror_plane: None,
        reverse: None,
        table_pattern: None,
        other_sources: false,
        copy_word: None,
    }
}

fn walked(patterns: Vec<PatternSeeds>) -> WalkedPatterns {
    WalkedPatterns::from([("lane".to_owned(), patterns)])
}

fn listed(name: &str) -> bool {
    matches!(name, "D1" | "D3")
}

#[test]
fn a_direction_of_other_than_unit_length_states_no_axis() {
    for direction in [[0.0; 3], [0.0, 2.0, 0.0]] {
        let mut stretched = pattern("CirPattern1", TAU);
        stretched.axis = Some((
            [0.0, 0.0, 0.0, 0.0, direction[0], direction[1], direction[2]],
            0,
        ));
        let found =
            walked_circular(&walked(vec![stretched]), "lane", "CirPattern1", listed).unwrap();
        assert_eq!(found.axis, None);
    }
}

#[test]
fn non_positive_or_nan_axis_length_states_no_axis() {
    for length in [-0.0, -1.0, f64::NAN] {
        let mut invalid = pattern("CirPattern1", TAU);
        invalid.axis = Some(([length, 0.0, 0.0005, 0.0, 0.0, 1.0, 0.0], 1));
        let found = walked_circular(&walked(vec![invalid]), "lane", "CirPattern1", listed).unwrap();
        assert_eq!(found.axis, None, "length {length}");
    }
    let mut infinite = pattern("CirPattern1", TAU);
    infinite.axis = Some(([0.0, 0.0, 0.0005, 0.0, 0.0, 1.0, 0.0], 1));
    let found = walked_circular(&walked(vec![infinite]), "lane", "CirPattern1", listed).unwrap();
    assert!(found.axis.is_some());
    assert_eq!(found.segment, None);

    let mut zero_segment = pattern("CirPattern1", TAU);
    zero_segment.axis = Some(([0.0, 0.0, 0.0005, 0.0, 0.0, 1.0, 0.0], 1));
    zero_segment.axis_line = true;
    let found =
        walked_circular(&walked(vec![zero_segment]), "lane", "CirPattern1", listed).unwrap();
    assert_eq!(found.axis, None);
    assert_eq!(found.segment, None);
}
