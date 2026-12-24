// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::{describe, measurement_deviations};

const APART: &str = "the two feet lie the value of the parameter apart along the dimension axis";
const NOT_APART: &str =
    "the two feet do not lie the value of the parameter apart along the dimension axis";
const MIDDLE: &str = "the third point lies over the middle of the feet";
const NOT_MIDDLE: &str = "the third point does not lie over the middle of the feet";

/// The points of the depth `D1` of `box`: 10 mm along x.
const BOX: [[f64; 2]; 3] = [[0.0, 10.0], [10.0, 10.0], [5.0, 20.0]];

#[test]
fn the_points_of_a_depth_agree_with_its_value() {
    assert_eq!(
        describe(&BOX, Some([1.0, 0.0]), Some(10.0)),
        format!("{APART}, and {MIDDLE}")
    );
    assert_eq!(
        describe(&BOX, Some([-1.0, 0.0]), Some(10.0)),
        format!("{APART}, and {MIDDLE}")
    );
}

#[test]
fn another_value_axis_or_text_place_is_named() {
    assert_eq!(
        describe(&BOX, Some([1.0, 0.0]), Some(11.0)),
        format!("{NOT_APART}, and {MIDDLE}")
    );
    assert_eq!(
        describe(&BOX, Some([0.0, 1.0]), Some(10.0)),
        format!("{NOT_APART}, and {NOT_MIDDLE}")
    );
    let moved = [BOX[0], BOX[1], [7.0, 20.0]];
    assert_eq!(
        describe(&moved, Some([1.0, 0.0]), Some(10.0)),
        format!("{APART}, and {NOT_MIDDLE}")
    );
}

#[test]
fn what_is_not_read_is_not_compared() {
    assert!(describe(&BOX, None, Some(10.0)).starts_with("the dimension axis is not read"));
    assert!(describe(&BOX, Some([1.0, 0.0]), None).starts_with("the parameter is no length"));
}

/// The deviations of a dimension of 10 mm whose measurement states `value`
/// centimetres and whose tolerance record holds `tolerance`.
fn deviations(value: &str, tolerance: &str, length: Option<f64>) -> Vec<String> {
    let text = format!(
        "DATA;#1=LINEARDIMENSION($,$,$,#2);\
         #2=DIMENSIONANNOTATION($,9.,(),.F.,.F.,.F.,-1,$,$,0,$,.F.,#3);\
         #3=COMPOSITEMEASUREMENT((#4));\
         #4=MEASUREMENT(#5,$,{value},.F.,.T.,.F.,'',-1);\
         #5=TOLERANCE({tolerance});\
         #6=LINEARDIMENSION($,$,$,$);ENDSEC;"
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let part = crate::part21::parse(&ctx, text.as_bytes()).unwrap();
    assert_eq!(
        measurement_deviations(&part, part.get(6).unwrap(), length),
        ["the measurement of the dimension is not read"]
    );
    measurement_deviations(&part, part.get(1).unwrap(), length)
}

const NO_TOLERANCE: &str = "0.,0.,0,'','','','',0";

#[test]
fn a_measurement_that_repeats_the_parameter_states_nothing_further() {
    let none: [String; 0] = [];
    assert_eq!(deviations("1.", NO_TOLERANCE, Some(10.0)), none);
    // A value is not compared with a parameter that is no length.
    assert_eq!(deviations("2.", NO_TOLERANCE, None), none);
}

#[test]
fn another_measured_value_and_a_tolerance_are_named() {
    assert_eq!(
        deviations("1.25", NO_TOLERANCE, Some(10.0)),
        ["the measurement states 12.5 mm, and the parameter 10 mm"]
    );
    assert_eq!(
        deviations("$", NO_TOLERANCE, Some(10.0)),
        ["the measurement states no value"]
    );
    for tolerance in ["0.01,-0.01,1,'','','','',0", "0.,0.,0,'','H7','','',0"] {
        assert_eq!(
            deviations("1.", tolerance, Some(10.0)),
            ["the TOLERANCE record #5 states a tolerance that is not mapped"],
            "{tolerance}"
        );
    }
}
