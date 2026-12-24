// SPDX-License-Identifier: Apache-2.0

use crate::FcstdCodec;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_measure::test_support::round_trip::measured;
use std::io::Cursor;

const LENGTH_TOLERANCE: f64 = 1.0e-12;
const ANGLE_TOLERANCE: f64 = 1.0e-12;
const RATIO_TOLERANCE: f64 = 1.0e-12;
const WEIGHT_TOLERANCE: f64 = 1.0e-12;
const MEASURE_LENGTH_TOLERANCE: f64 = 1.0e-6;
const MEASURE_BBOX_TOLERANCE: f64 = 1.0e-6;

#[test]
fn authored_constraint_families_keep_operands_and_values() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    assert_eq!(design.sketches.len(), 7);
    assert_eq!(design.parameters.len(), 9);
    for sketch in &design.sketches {
        let feature = design
            .features
            .iter()
            .find(|feature| feature.id == sketch.owner)
            .unwrap();
        assert!(matches!(&feature.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Sketch(id) if id == &sketch.id));
        let plane = json::to_value(&sketch.plane).unwrap();
        assert_eq!(
            plane["resolved"]["origin"],
            json!({"x":0.0,"y":0.0,"z":0.0})
        );
        assert_eq!(
            plane["resolved"]["z_axis"],
            json!({"x":0.0,"y":0.0,"z":1.0})
        );
        assert_eq!(
            plane["resolved"]["x_axis"],
            json!({"x":1.0,"y":0.0,"z":0.0})
        );
    }
    let entity_id = |name: &str, index: usize| format!("fcstd:design:sketch-entity#{name}:{index}");
    let constraint = |name: &str, index: usize| {
        let id = format!("fcstd:design:sketch-constraint#{name}:{index}");
        design
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.id.as_str() == id)
            .unwrap()
    };
    for (index, kind, a, b) in [
        (1, "horizontal", "1", None),
        (2, "vertical", "2", None),
        (3, "parallel", "3", Some("4")),
        (4, "perpendicular", "5", Some("6")),
        (5, "tangent", "7", Some("8")),
        (7, "coincident", "9:end", Some("10:start")),
        (8, "coincident", "11:start", Some("12")),
    ] {
        let relation = json::to_value(&constraint("GeometricRelations", index).relation).unwrap();
        assert_eq!(relation["kind"], kind);
        assert_eq!(
            relation["value"]["a"]["value"],
            format!("fcstd:design:sketch-entity#GeometricRelations:{a}")
        );
        if let Some(b) = b {
            assert_eq!(
                relation["value"]["b"]["value"],
                format!("fcstd:design:sketch-entity#GeometricRelations:{b}")
            );
        }
    }
    let equal = json::to_value(&constraint("GeometricRelations", 6).relation).unwrap();
    assert_eq!(equal["kind"], "equal");
    assert_eq!(
        equal["value"]["members"],
        json!([
            {"kind":"entity", "value":entity_id("GeometricRelations", 14)},
            {"kind":"entity", "value":entity_id("GeometricRelations", 15)}
        ])
    );
    let fixed = json::to_value(&constraint("GeometricRelations", 9).relation).unwrap();
    assert_eq!(fixed["kind"], "fixed");
    assert_eq!(
        fixed["value"]["of"]["value"],
        entity_id("GeometricRelations", 13)
    );
    let symmetry = json::to_value(&constraint("SymmetryRelation", 1).relation).unwrap();
    assert_eq!(symmetry["kind"], "symmetric");
    for (field, index) in [("a", 1), ("b", 2)] {
        assert_eq!(
            symmetry["value"][field]["value"],
            format!("{}:start", entity_id("SymmetryRelation", index))
        );
    }
    assert_eq!(
        symmetry["value"]["about"]["value"],
        entity_id("SymmetryRelation", 3)
    );
    let inactive = constraint("InactiveRelation", 1);
    assert_eq!(
        inactive.active,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(false))
    );
    for (name, index, expected, tolerance) in [
        ("DimensionalRelations", 1, 9.0, LENGTH_TOLERANCE),
        ("DimensionalRelations", 2, 11.0, LENGTH_TOLERANCE),
        ("DimensionalRelations", 3, 8.0, LENGTH_TOLERANCE),
        ("DimensionalRelations", 4, 4.0, LENGTH_TOLERANCE),
        (
            "DimensionalRelations",
            5,
            std::f64::consts::FRAC_PI_4,
            ANGLE_TOLERANCE,
        ),
        ("DimensionalRelations", 6, 4.0, LENGTH_TOLERANCE),
        ("DimensionalRelations", 7, 8.0, LENGTH_TOLERANCE),
        ("OpticalRelation", 1, 1.25, RATIO_TOLERANCE),
        ("SplineWeightRelation", 2, 1.0, WEIGHT_TOLERANCE),
    ] {
        let id = format!("fcstd:design:parameter#{name}:constraint:{index}");
        let parameter = design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id)
            .unwrap();
        let Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) = &parameter.value
        else {
            panic!("{name} parameter {index}")
        };
        assert!(
            (value.get() - expected).abs() < tolerance,
            "{name} parameter {index}"
        );
        let relation = json::to_value(&constraint(name, index).relation)
            .unwrap()
            .to_string();
        assert!(relation.contains(&id), "{name} constraint {index}");
    }
    for (name, index, kind, number) in [
        ("InternalAlignmentRelations", 2, "major_axis", None),
        ("InternalAlignmentRelations", 3, "minor_axis", None),
        ("InternalAlignmentRelations", 4, "focus", Some(1)),
        ("InternalAlignmentRelations", 5, "focus", Some(2)),
        ("SplineWeightRelation", 2, "pole", Some(0)),
        ("SplineWeightRelation", 3, "pole", Some(1)),
        ("SplineWeightRelation", 4, "pole", Some(2)),
        ("SplineWeightRelation", 5, "pole", Some(3)),
        ("SplineWeightRelation", 6, "knot", Some(0)),
        // The first knot has multiplicity 4.
        ("SplineWeightRelation", 7, "knot", Some(4)),
    ] {
        let id = entity_id(name, index);
        let entity = design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str() == id)
            .unwrap();
        let roles = json::to_value(&entity.roles).unwrap();
        assert_eq!(roles[0]["of"], entity_id(name, 1));
        assert_eq!(roles[0]["role"]["kind"], kind);
        if let Some(number) = number {
            assert_eq!(roles[0]["role"]["value"], number);
        }
    }
    let spline = design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str() == entity_id("SplineWeightRelation", 1))
        .unwrap();
    let wire = json::to_value(&spline.definition).unwrap();
    assert_eq!(wire["value"]["kind"], "nurbs");
    assert_eq!(wire["value"]["value"]["degree"], 3);
    assert_eq!(wire["value"]["value"]["periodic"], false);
    assert_eq!(
        wire["value"]["value"]["knots"],
        json!([0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
    );
    assert_eq!(
        wire["value"]["value"]["poles"]["points"],
        json!([
            {"point":{"u":0.0,"v":0.0},"weight":1.0},
            {"point":{"u":4.0,"v":8.0},"weight":1.2},
            {"point":{"u":8.0,"v":7.0},"weight":1.0},
            {"point":{"u":12.0,"v":2.0},"weight":1.0}
        ])
    );
}

#[test]
fn authored_constraint_sketches_keep_saved_geometry() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    let entity = |name: &str, index: usize| {
        let suffix = format!("#{name}:{index}");
        {
            let item = design
                .sketch_entities
                .iter()
                .find(|e| e.id.as_str().ends_with(&suffix))
                .unwrap();
            let helper =
                matches!(name, "InternalAlignmentRelations" | "SplineWeightRelation") && index > 1;
            assert_eq!(item.construction, Some(helper), "{name} entity {index}");
            item
        }
    };
    for &(name, index, expected) in LINESEGMENT_GEOMETRY {
        let cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { start, end },
        ) = &entity(name, index).definition
        else {
            panic!("{name} line {index}")
        };
        for (actual, expected) in [start.get().u, start.get().v, end.get().u, end.get().v]
            .into_iter()
            .zip(expected)
        {
            assert!(
                (actual - expected).abs() < LENGTH_TOLERANCE,
                "{name} line {index}"
            );
        }
    }
    for &(name, index, expected) in CIRCLE_GEOMETRY {
        let cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Circle { center, radius },
        ) = &entity(name, index).definition
        else {
            panic!("{name} circle {index}")
        };
        for (actual, expected) in [center.get().u, center.get().v, radius.get()]
            .into_iter()
            .zip(expected)
        {
            assert!(
                (actual - expected).abs() < LENGTH_TOLERANCE,
                "{name} circle {index}"
            );
        }
    }
    for &(name, index, expected) in GEOMPOINT_GEOMETRY {
        let cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Point(position),
        ) = &entity(name, index).definition
        else {
            panic!("{name} point {index}")
        };
        for (actual, expected) in [position.get().u, position.get().v]
            .into_iter()
            .zip(expected)
        {
            assert!(
                (actual - expected).abs() < LENGTH_TOLERANCE,
                "{name} point {index}"
            );
        }
    }
    for &(name, index, expected) in ELLIPSE_GEOMETRY {
        let cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
                center,
                radii,
                major: direction,
                range,
            },
        ) = &entity(name, index).definition
        else {
            panic!("{name} ellipse {index}")
        };
        assert!(range.is_none());
        let [u, v, major, minor, angle] = expected;
        for (actual, expected) in [
            center.get().u,
            center.get().v,
            radii[0].get(),
            radii[1].get(),
        ]
        .into_iter()
        .zip([u, v, major, minor])
        {
            assert!(
                (actual - expected).abs() < LENGTH_TOLERANCE,
                "{name} ellipse {index}"
            );
        }
        assert!(
            (direction.get()[1].atan2(direction.get()[0]) - angle).abs() < ANGLE_TOLERANCE,
            "{name} ellipse {index}"
        );
    }
}
const LINESEGMENT_GEOMETRY: &[(&str, usize, [f64; 4])] = &[
    ("GeometricRelations", 1, [0.0, 0.0, 10.0, 0.0]),
    ("GeometricRelations", 2, [15.0, 0.0, 15.0, 10.0]),
    (
        "GeometricRelations",
        3,
        [20.0, 0.0, 30.0, 3.999_999_999_999_999_6],
    ),
    ("GeometricRelations", 4, [20.0, 8.0, 30.0, 12.0]),
    (
        "GeometricRelations",
        5,
        [35.0, 0.0, 45.0, 3.999_999_999_999_999_6],
    ),
    ("GeometricRelations", 6, [39.0, -5.0, 35.0, 5.0]),
    (
        "GeometricRelations",
        7,
        [
            50.011_794_536_369_5,
            -0.363_461_244_864_965_2,
            59.967_351_517_734_06,
            2.058_809_666_393_605_7,
        ],
    ),
    (
        "GeometricRelations",
        8,
        [
            59.997_898_689_119_474,
            2.066_242_050_618_975,
            65.022_955_256_776_97,
            3.288_880_660_800_522_5,
        ],
    ),
    ("GeometricRelations", 9, [70.0, 0.0, 80.0, 3.0]),
    ("GeometricRelations", 10, [80.0, 3.0, 90.0, 6.0]),
    (
        "GeometricRelations",
        11,
        [95.0, 0.0, 105.0, 3.999_999_999_999_999_6],
    ),
    (
        "GeometricRelations",
        12,
        [95.0, 0.0, 105.0, -3.999_999_999_999_999_6],
    ),
    (
        "GeometricRelations",
        13,
        [110.0, 0.0, 120.0, 3.999_999_999_999_999_6],
    ),
    (
        "DimensionalRelations",
        1,
        [-0.062_257_748_326_953_2, 0.0, 8.0, 4.0],
    ),
    (
        "DimensionalRelations",
        2,
        [15.106_777_054_548_552, 0.031_622_776_601_683_8, 18.0, 3.0],
    ),
    (
        "DimensionalRelations",
        3,
        [24.936_754_446_796_634, 4.968_377_223_398_316, 28.0, 9.0],
    ),
    ("DimensionalRelations", 4, [35.0, 0.0, 43.0, 4.0]),
    ("DimensionalRelations", 5, [50.0, 0.0, 58.0, 4.0]),
    ("DimensionalRelations", 6, [65.0, 0.0, 75.0, 0.0]),
    (
        "DimensionalRelations",
        7,
        [65.0, 0.0, 72.0, 7.000_000_000_000_001],
    ),
    ("SymmetryRelation", 1, [-8.0, 3.0, -6.0, 5.0]),
    ("SymmetryRelation", 2, [8.0, 3.0, 6.0, 5.0]),
    ("SymmetryRelation", 3, [0.0, -10.0, 0.0, 10.0]),
    ("InactiveRelation", 1, [0.0, 0.0, 10.0, 0.0]),
    ("InternalAlignmentRelations", 2, [12.0, 0.0, -12.0, 0.0]),
    ("InternalAlignmentRelations", 3, [0.0, 5.0, 0.0, -5.0]),
    (
        "OpticalRelation",
        1,
        [
            -10.041_197_527_567_036,
            -4.916_827_177_867_217_5,
            0.041_197_527_567_035_8,
            -0.083_172_822_132_782_5,
        ],
    ),
    (
        "OpticalRelation",
        2,
        [
            0.121_227_646_125_801_1,
            -0.287_633_877_610_994,
            7.878_772_353_874_199,
            7.136_414_264_868_549,
        ],
    ),
    (
        "OpticalRelation",
        3,
        [
            -11.999_973_848_754_916,
            0.037_597_603_995_338_3,
            11.999_973_848_754_916,
            -0.037_597_603_995_338_3,
        ],
    ),
];

const CIRCLE_GEOMETRY: &[(&str, usize, [f64; 3])] = &[
    ("GeometricRelations", 14, [55.0, 0.0, 5.0]),
    ("GeometricRelations", 15, [55.0, 12.0, 5.0]),
    ("DimensionalRelations", 8, [85.0, 0.0, 4.0]),
    ("DimensionalRelations", 9, [100.0, 0.0, 4.0]),
    ("SplineWeightRelation", 2, [0.0, 0.0, 1.0]),
    ("SplineWeightRelation", 3, [4.0, 8.0, 1.2]),
    ("SplineWeightRelation", 4, [8.0, 7.0, 1.0]),
    ("SplineWeightRelation", 5, [12.0, 2.0, 1.0]),
];

const GEOMPOINT_GEOMETRY: &[(&str, usize, [f64; 2])] = &[
    (
        "InternalAlignmentRelations",
        4,
        [10.908_712_114_635_714, 0.0],
    ),
    (
        "InternalAlignmentRelations",
        5,
        [-10.908_712_114_635_714, 0.0],
    ),
    ("SplineWeightRelation", 6, [0.0, 0.0]),
    ("SplineWeightRelation", 7, [12.0, 2.0]),
];

const ELLIPSE_GEOMETRY: &[(&str, usize, [f64; 5])] =
    &[("InternalAlignmentRelations", 1, [0.0, 0.0, 12.0, 5.0, -0.0])];

fn sketch_body<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a cadmpeg_ir::ids::BodyId {
    let prefix = format!("fcstd:model:body#{name}:Shape:");
    ir.design
        .scopes
        .iter()
        .flat_map(|scope| &scope.unproduced)
        .find(|id| id.as_str().starts_with(&prefix))
        .unwrap_or_else(|| panic!("one {name} sketch body"))
}

#[test]
fn authored_constraint_sketches_have_source_derived_bboxes() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let report = measured("sketch_constraints", decoded.ir()).unwrap();
    for (name, expected) in [
        ("GeometricRelations", [0.0, -5.0, 0.0, 120.0, 17.0, 0.0]),
        (
            "InternalAlignmentRelations",
            [-12.0, -5.0, 0.0, 12.0, 5.0, 0.0],
        ),
    ] {
        let body_id = sketch_body(decoded.ir(), name);
        let body = report
            .bodies()
            .iter()
            .find(|body| body.body() == body_id.as_str())
            .unwrap();
        let bbox = body.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(expected)
        {
            assert!(
                (actual.get() - expected).abs() < MEASURE_BBOX_TOLERANCE,
                "{name} sketch bbox"
            );
        }
    }
}

#[test]
fn authored_symmetry_constraint_sketch_has_source_derived_measures() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let body_id = sketch_body(decoded.ir(), "SymmetryRelation");
    let report = measured("sketch_constraints", decoded.ir()).unwrap();
    let body = report
        .bodies()
        .iter()
        .find(|body| body.body() == body_id.as_str())
        .unwrap();
    let length = body
        .length()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    let expected_length = 20.0 + 4.0 * std::f64::consts::SQRT_2;
    assert!(
        (length - expected_length).abs() < MEASURE_LENGTH_TOLERANCE,
        "symmetry sketch length {length}"
    );
    let bbox = body.bbox().measured().unwrap().value();
    for (actual, expected) in bbox
        .min
        .coordinates()
        .into_iter()
        .chain(bbox.max.coordinates())
        .zip([-8.0, -10.0, 0.0, 8.0, 10.0, 0.0])
    {
        assert!(
            (actual.get() - expected).abs() < MEASURE_BBOX_TOLERANCE,
            "symmetry sketch bbox"
        );
    }
}

#[test]
fn authored_constraint_sketches_have_source_derived_measures() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .unwrap();
    let report = measured("sketch_constraints", decoded.ir()).unwrap();
    let length = |name: &str| {
        let body_id = sketch_body(decoded.ir(), name);
        let body = report
            .bodies()
            .iter()
            .find(|body| body.body() == body_id.as_str())
            .unwrap();
        body.length()
            .as_ref()
            .unwrap_or_else(|| panic!("{name} sketch length"))
            .measured()
            .unwrap_or_else(|| panic!("{name} measured sketch length"))
            .value()
            .value
            .get()
    };

    let assert_bounds = |name: &str, expected: [f64; 6]| {
        let body_id = sketch_body(decoded.ir(), name);
        let body = report
            .bodies()
            .iter()
            .find(|body| body.body() == body_id.as_str())
            .unwrap();
        let bbox = body.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(expected)
        {
            assert!(
                (actual.get() - expected).abs() < MEASURE_BBOX_TOLERANCE,
                "{name} sketch bounds"
            );
        }
    };
    assert!(
        (length("GeometricRelations") - 194.522_430_401_012_12).abs() < MEASURE_LENGTH_TOLERANCE,
        "GeometricRelations total curve length"
    );

    assert!(
        (length("DimensionalRelations") - 106.261_983_410_878_03).abs() < MEASURE_LENGTH_TOLERANCE,
        "DimensionalRelations total curve length"
    );
    assert_bounds(
        "DimensionalRelations",
        [-0.062_257_748_326_953_2, -4.0, 0.0, 104.0, 9.0, 0.0],
    );

    assert!(
        (length("InactiveRelation") - 10.0).abs() < MEASURE_LENGTH_TOLERANCE,
        "InactiveRelation source curve length"
    );
    assert_bounds("InactiveRelation", [0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
    assert!(
        (length("InternalAlignmentRelations") - 55.695_949_371_084_74).abs()
            < MEASURE_LENGTH_TOLERANCE,
        "InternalAlignmentRelations ellipse circumference"
    );

    assert!(
        (length("OpticalRelation") - 45.918_847_849_580_55).abs() < MEASURE_LENGTH_TOLERANCE,
        "OpticalRelation total segment length"
    );
    assert_bounds(
        "OpticalRelation",
        [
            -11.999_973_848_754_916,
            -4.916_827_177_867_217_5,
            0.0,
            11.999_973_848_754_916,
            7.136_414_264_868_549,
            0.0,
        ],
    );

    assert!(
        (length("SplineWeightRelation") - 16.370_021_786_136_288).abs() < MEASURE_LENGTH_TOLERANCE,
        "SplineWeightRelation rational cubic arc length"
    );
    assert_bounds(
        "SplineWeightRelation",
        [0.0, 0.0, 0.0, 12.0, 6.025_648_249_403_19, 0.0],
    );
}
