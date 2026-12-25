// SPDX-License-Identifier: Apache-2.0
//! The section a wall's properties give, against sections worked by hand.

use super::*;

const EPS: f64 = 1.0e-12;

fn wall(degrees: f64, datum: HeightDatum, position: BendPosition) -> ReadWall {
    let zero = NonNegativeLength::new(0.0).expect("zero");
    ReadWall {
        edges: ReadSelection {
            property: "base".to_owned(),
            links: Vec::new(),
        },
        length: PositiveLength::new(20.0).expect("length"),
        datum,
        angle: Angle::new(degrees.to_radians()).expect("angle"),
        radius: PositiveLength::new(1.0).expect("radius"),
        position,
        gaps: Gaps {
            gap1: zero,
            gap2: zero,
            swapped: false,
        },
        relief: None,
        k_factor: None,
        corner: None,
        unfold: false,
        flat: None,
    }
}

fn assert_corners(wall: &ReadWall, expected: [[f64; 2]; 6]) {
    let section = section(wall, 2.0).expect("section");
    for (corner, expected) in section.corners.iter().zip(expected) {
        for (value, expected) in corner.iter().zip(expected) {
            assert!((value - expected).abs() < EPS, "{:?}", section.corners);
        }
    }
}

#[test]
fn an_outer_sharp_length_runs_from_the_outer_face_of_the_plate() {
    assert_corners(
        &wall(90.0, HeightDatum::OuterSharp, BendPosition::MaterialInside),
        [
            [-3.0, 0.0],
            [-3.0, -2.0],
            [-2.0, 1.0],
            [0.0, 1.0],
            [-2.0, 18.0],
            [0.0, 18.0],
        ],
    );
}

#[test]
fn an_inner_sharp_length_runs_from_the_inner_face_of_the_plate() {
    assert_corners(
        &wall(90.0, HeightDatum::InnerSharp, BendPosition::AtEdge),
        [
            [0.0, 0.0],
            [0.0, -2.0],
            [1.0, 1.0],
            [3.0, 1.0],
            [1.0, 20.0],
            [3.0, 20.0],
        ],
    );
}

#[test]
fn an_acute_bend_inside_the_edge_starts_one_outer_radius_from_it() {
    let half_root = 0.5 * 3.0_f64.sqrt();
    let tip = [3.0f64.sqrt() - 3.0 + 10.0, 20.0 * half_root - 2.0];
    assert_corners(
        &wall(
            60.0,
            HeightDatum::OuterSharp,
            BendPosition::OuterRadiusInside,
        ),
        [
            [-3.0, 0.0],
            [-3.0, -2.0],
            [half_root - 3.0, 0.5],
            [3.0 * half_root - 3.0, -0.5],
            [tip[0] - 2.0 * half_root, tip[1] + 1.0],
            tip,
        ],
    );
}

#[test]
fn a_bend_that_takes_the_whole_length_has_no_section() {
    let mut short = wall(90.0, HeightDatum::OuterSharp, BendPosition::AtEdge);
    short.length = PositiveLength::new(3.0).expect("length");
    assert!(section(&short, 2.0).is_none());
}

#[test]
fn a_gap_is_at_the_start_of_the_edge_unless_the_shape_says_otherwise() {
    let mut gaps = Gaps {
        gap1: NonNegativeLength::new(30.0).expect("gap"),
        gap2: NonNegativeLength::new(20.0).expect("gap"),
        swapped: false,
    };
    assert!(gaps
        .at_ends()
        .iter()
        .zip([30.0, 20.0])
        .all(|(value, expected)| (value - expected).abs() < EPS));
    gaps.swapped = true;
    assert!(gaps
        .at_ends()
        .iter()
        .zip([20.0, 30.0])
        .all(|(value, expected)| (value - expected).abs() < EPS));
}

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("fcstd:design:feature#{name}")).expect("feature id")
}

fn read_feature(name: &str, operation: ReadOperation) -> ReadFeature {
    ReadFeature {
        id: feature_id(name),
        object: name.to_owned(),
        kind: String::new(),
        name: None,
        ordinal: 0,
        suppressed: None,
        refine: None,
        fuzzy: None,
        operation,
        state: BTreeMap::new(),
        outputs: Vec::new(),
        dependencies: Vec::new(),
    }
}

/// A spreadsheet stands for each member that leaves the Body as it is.
#[test]
fn a_member_starts_from_the_last_member_that_can_change_the_body() {
    let features = [
        read_feature("Plate", ReadOperation::Stored),
        read_feature("Wall", ReadOperation::Native(BTreeMap::new())),
        read_feature("Table", ReadOperation::Spreadsheet),
        read_feature("Fold", ReadOperation::Stored),
    ];
    let body = ReadBody {
        children: ["Plate", "Wall", "Table", "Unread", "Fold"]
            .map(feature_id)
            .to_vec(),
        tip: Some(feature_id("Fold")),
    };
    let found = entering(&[body], &features);
    let of = |name: &str| found.get(&feature_id(name)).map(String::as_str);
    assert_eq!(of("Plate"), None);
    assert_eq!(of("Wall"), Some("Plate"));
    assert_eq!(of("Table"), Some("Wall"));
    assert_eq!(of("Fold"), Some("Wall"));
}
