// SPDX-License-Identifier: Apache-2.0
//! Definitions and positions of datums and lines over synthetic named records
//! (`catia.md` §7.3.3, Datums).

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use crate::design_v11::tests::{decode, design_findings, entity, has_loss};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_e5::e5_point_groups;
use crate::test_support::test_feature_tree::{named_part, NamedEntity, Property, Stored};
use crate::test_support::test_naming_report;

/// The element under test and its definition record.
const ELEMENT: u8 = 5;
const DEFINITION: u8 = 6;
const XY_PLANE: u8 = 7;

/// A part whose set lists `members`, with no design finding.
fn part(members: &[u8], records: Vec<NamedEntity>) -> EditableDecodeResult {
    let stream = named_part(members, records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// The definition of the feature `entity_id`, and whether it leaves a stored
/// operand unread.
fn feature(result: &EditableDecodeResult, entity_id: u8) -> (Value, bool) {
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == u32::from(entity_id))
        .expect("the stated feature");
    (
        to_value(&feature.definition.operation).unwrap()["value"].clone(),
        feature.unstated.is_some(),
    )
}

fn plane(result: &EditableDecodeResult, entity_id: u8) -> (Value, bool) {
    let (datum, unstated) = feature(result, entity_id);
    (datum["element"]["value"].clone(), unstated)
}

fn scalar(entity_id: u8, class: &'static str, value: f64) -> NamedEntity {
    NamedEntity::new(entity_id, class).stores(Stored::Real(value))
}

fn element(class: &'static str) -> NamedEntity {
    NamedEntity::new(ELEMENT, class).one("TypeObject", DEFINITION)
}

fn xy_plane() -> NamedEntity {
    NamedEntity::new(XY_PLANE, "GSMPlane").named("xy-plane")
}

fn vector(value: &Value) -> [f64; 3] {
    ["x", "y", "z"].map(|name| value[name].as_f64().expect("a component"))
}

fn near(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual - expected).abs() < 1.0e-9, "{actual} {expected}");
    }
}

/// The relation, the subject, and the kind of the value or of the dimension of
/// each input.
fn relations(construction: &Value) -> Vec<(String, String)> {
    construction["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            let role = &input["role"];
            (
                role["subject"].as_str().unwrap_or_default().to_owned(),
                role["relation"]["kind"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

fn roles(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(subject, relation)| ((*subject).to_owned(), (*relation).to_owned()))
        .collect()
}

fn assumed(result: &EditableDecodeResult) -> bool {
    has_loss(result, CatiaLossCode::DesignDatumDefinitionAssumed, "")
}

fn unplaced(result: &EditableDecodeResult) -> bool {
    has_loss(result, CatiaLossCode::DesignDatumUnplaced, "")
}

fn offset(orientation: u8, reference: NamedEntity) -> Vec<NamedEntity> {
    vec![
        element("GSMPlane"),
        NamedEntity::new(DEFINITION, "GSMPlaneOffset")
            .one("RefPlane", XY_PLANE)
            .one("Distance", 8)
            .property("Orientation", Property::Integer(orientation)),
        reference,
        scalar(8, "LENGTH", 10.0),
    ]
}

/// An offset plane lies at its distance from its reference plane, along the
/// normal or against it.
#[test]
fn an_offset_plane_lies_at_its_distance() {
    for (orientation, dimension, z) in [(0, "parameter", 10.0), (1, "negated", -10.0)] {
        let result = part(&[ELEMENT], offset(orientation, xy_plane()));
        let (plane, unstated) = plane(&result, ELEMENT);
        assert!(!unstated);
        assert_eq!(relations(&plane), roles(&[("whole", "offset")]));
        let input = &plane["inputs"][0];
        assert_eq!(input["value"]["value"]["kind"], dimension);
        let pick = &input["reference"]["value"]["picks"]["value"][0]["target"];
        assert_eq!(pick["kind"], "datum");
        near(vector(&plane["resolved"]["origin"]), [0.0, 0.0, z]);
        near(vector(&plane["resolved"]["normal"]), [0.0, 0.0, 1.0]);
        near(vector(&plane["resolved"]["x_axis"]), [1.0, 0.0, 0.0]);
        assert!(!assumed(&result) && !unplaced(&result));
    }
}

/// The normal of a plane offset from a face is against the outward normal of
/// the face. A sketch on the plane gives its position.
#[test]
fn a_sketch_places_a_plane_offset_from_a_face() {
    let face = || NamedEntity::new(XY_PLANE, "FeatureRSUR");
    let alone = part(&[ELEMENT], offset(0, face()));
    let (stated, _) = plane(&alone, ELEMENT);
    assert_eq!(stated["inputs"][0]["value"]["value"]["kind"], "negated");
    assert!(stated["resolved"].is_null());
    assert!(unplaced(&alone) && !assumed(&alone));

    let mut records = offset(0, face());
    records.extend([
        NamedEntity::new(9, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 10),
        NamedEntity::new(10, "SketchSupport")
            .one("GenerElts", ELEMENT)
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 4.0, 5.0, 6.0]),
            ),
    ]);
    let result = part(&[ELEMENT, 9], records);
    let (placed, _) = plane(&result, ELEMENT);
    near(vector(&placed["resolved"]["origin"]), [4.0, 5.0, 6.0]);
    near(vector(&placed["resolved"]["normal"]), [1.0, 0.0, 0.0]);
    assert!(!unplaced(&result));
    let sketch = to_value(&result.ir().design.sketches[0]).unwrap();
    let support = &sketch["plane"]["inputs"][0];
    assert_eq!(support["role"]["relation"]["kind"], "coincident");
    let pick = &support["reference"]["value"]["picks"]["value"][0]["target"];
    assert_eq!(pick["kind"], "datum");
}

/// The normal of a sketch with `SupportElts` can be opposite to that of its
/// plane, so the sketch gives the position under an assumption, and only where
/// no other source does. `GenerElts` puts the sketch on the plane with the same
/// normal.
#[test]
fn a_sketch_with_either_normal_places_a_plane_last() {
    let sketch = |first: u8, field: &'static str, normal: f64| {
        [
            NamedEntity::new(first, "PRTSketch")
                .named("Sketch")
                .one("AbsoluteAxis", first + 1),
            NamedEntity::new(first + 1, "SketchSupport")
                .one(field, ELEMENT)
                .property(
                    "DataBloc",
                    Property::Reals(vec![1.0, 0.0, 0.0, 0.0, normal, 0.0, 0.0, 0.0, 6.0]),
                ),
        ]
    };
    let face = NamedEntity::new(XY_PLANE, "FeatureRSUR");
    let either = sketch(9, "SupportElts", -1.0);

    let mut records = offset(0, face);
    records.extend(either.clone());
    let alone = part(&[ELEMENT, 9], records.clone());
    let (placed, _) = plane(&alone, ELEMENT);
    near(vector(&placed["resolved"]["normal"]), [0.0, 0.0, -1.0]);
    assert!(assumed(&alone) && !unplaced(&alone));

    records.extend(sketch(11, "GenerElts", 1.0));
    let both = part(&[ELEMENT, 9, 11], records);
    let (placed, _) = plane(&both, ELEMENT);
    near(vector(&placed["resolved"]["normal"]), [0.0, 0.0, 1.0]);
    assert!(!assumed(&both) && !unplaced(&both));

    // The equation of the plane is a source before the sketch.
    let (ratios, mut records) = coordinates(20, "Real", &[0.0, 0.0, 1.0]);
    records.extend([
        element("GSMPlane"),
        NamedEntity::new(DEFINITION, "GSMPlaneEquation")
            .list("Ratio", &ratios)
            .one("Length", 8),
        scalar(8, "LENGTH", 6.0),
    ]);
    records.extend(either);
    let (placed, _) = plane(&part(&[ELEMENT, 9], records), ELEMENT);
    near(vector(&placed["resolved"]["normal"]), [0.0, 0.0, 1.0]);
}

/// The side of a plane offset from a surface is assumed.
#[test]
fn a_plane_offset_from_a_surface_has_an_assumed_side() {
    let surface = NamedEntity::new(XY_PLANE, "GSMBiDim");
    let result = part(&[ELEMENT], offset(0, surface));
    let (stated, _) = plane(&result, ELEMENT);
    assert_eq!(stated["inputs"][0]["value"]["value"]["kind"], "parameter");
    assert!(assumed(&result));
}

fn coordinates(first: u8, class: &'static str, values: &[f64]) -> (Vec<u8>, Vec<NamedEntity>) {
    (first..)
        .zip(values)
        .map(|(entity_id, value)| (entity_id, scalar(entity_id, class, *value)))
        .unzip()
}

/// A point states its three stored coordinates, in the frame of the part or
/// in the axis system that it selects.
#[test]
fn a_point_lies_at_its_coordinates() {
    let (ids, values) = coordinates(10, "LENGTH", &[1.0, 2.0, 3.0]);
    let point = |definition: NamedEntity, more: Vec<NamedEntity>| {
        let mut records = vec![element("GSMPoint"), definition];
        records.extend(values.iter().cloned());
        records.extend(more);
        part(&[ELEMENT], records)
    };
    let definition = || NamedEntity::new(DEFINITION, "GSMPointCoord").list("Values", &ids);
    let result = point(definition(), Vec::new());
    let (stated, unstated) = plane(&result, ELEMENT);
    assert!(!unstated);
    let stated = &stated[0];
    assert_eq!(relations(stated), roles(&[("whole", "coordinates")]));
    assert_eq!(
        stated["inputs"][0]["value"]["value"]["x"]["kind"],
        "parameter"
    );
    near(vector(&stated["resolved"]), [1.0, 2.0, 3.0]);
    assert!(!assumed(&result) && !unplaced(&result));

    let (axes, more) = coordinates(
        20,
        "Real",
        &[10.0, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    );
    let mut more = more;
    more.push(NamedEntity::new(40, "AxisSystem").list("_Coord", &axes));
    let result = point(definition().one("RefAxis", 40), more);
    let (stated, _) = plane(&result, ELEMENT);
    near(vector(&stated[0]["resolved"]), [8.0, 1.0, 3.0]);
    assert!(!assumed(&result));
}

/// An axis system has the origin and the directions that it stores. A
/// direction can have any length. An element that it selects replaces the
/// stored coordinates of that part.
#[test]
fn an_axis_system_has_its_stored_frame() {
    let (ids, mut records) = coordinates(
        20,
        "Real",
        &[1.0, 2.0, 3.0, 0.0, 0.0, 1.0, -5.0, 0.0, 0.0, 0.0, -1.0, 0.0],
    );
    records.push(xy_plane());
    records.push(
        NamedEntity::new(ELEMENT, "AxisSystem")
            .list("_Coord", &ids)
            .one("_ZAxis", XY_PLANE),
    );
    let result = part(&[ELEMENT], records);
    let (frame, unstated) = plane(&result, ELEMENT);
    assert!(!unstated);
    assert_eq!(
        relations(&frame),
        roles(&[
            ("whole", "parallel"),
            ("origin", "coordinates"),
            ("x_axis", "coordinates"),
            ("y_axis", "coordinates"),
        ])
    );
    near(vector(&frame["resolved"]["origin"]), [1.0, 2.0, 3.0]);
    near(vector(&frame["resolved"]["y_axis"]), [-1.0, 0.0, 0.0]);
    near(vector(&frame["resolved"]["z_axis"]), [0.0, -1.0, 0.0]);
}

/// An axis that selects a point runs from the origin of the system to it.
#[test]
fn an_axis_of_a_system_runs_to_its_point() {
    let (ids, mut records) = coordinates(
        20,
        "Real",
        &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    );
    records.push(element("GSMPoint"));
    records.push(NamedEntity::new(DEFINITION, "GSMPointCoord"));
    records.push(
        NamedEntity::new(40, "AxisSystem")
            .list("_Coord", &ids)
            .one("_YAxis", ELEMENT),
    );
    let result = part(&[ELEMENT, 40], records);
    let (frame, _) = plane(&result, 40);
    assert_eq!(relations(&frame)[0], roles(&[("y_axis", "coincident")])[0]);
    assert!(!assumed(&result));
}

/// The coordinates of a point on a plane are in a frame on that plane. The
/// second coordinate is along the stored direction. Without that direction,
/// and from a reference point, the reading is assumed.
#[test]
fn a_point_on_a_plane_has_two_coordinates() {
    let point = |second: Option<[f64; 3]>, from: Option<u8>| {
        let (ids, mut records) = coordinates(10, "LENGTH", &[4.0, 5.0]);
        let (ratios, components) = coordinates(20, "Real", &[0.0, 2.0, 7.0]);
        records.extend(components);
        let mut definition = NamedEntity::new(DEFINITION, "GSMPointOnPlane")
            .one("Support", XY_PLANE)
            .one("Direction", 9)
            .list("Values", &ids);
        if let Some(second) = second {
            definition = definition.property("Position", Property::Reals(second.to_vec()));
        }
        if let Some(from) = from {
            definition = definition.one("RefPoint", from);
        }
        records.extend([
            element("GSMPoint"),
            definition,
            NamedEntity::new(9, "GSMDirection")
                .one("RatioX", ratios[0])
                .one("RatioY", ratios[1])
                .one("RatioZ", ratios[2]),
            xy_plane(),
            NamedEntity::new(40, "GSMPoint"),
        ]);
        part(&[ELEMENT], records)
    };
    let in_plane = [
        ("whole", "coincident"),
        ("origin", "projection"),
        ("x_axis", "projection"),
    ];
    let stored = [&in_plane[..], &[("y_axis", "coordinates")]].concat();
    for (second, at, frame, open) in [
        (Some([-1.0, 0.0, 0.0]), [-5.0, 4.0, 0.0], &stored[..], false),
        (Some([1.0, 0.0, 0.0]), [5.0, 4.0, 0.0], &stored, false),
        (None, [-5.0, 4.0, 0.0], &in_plane, true),
        (Some([0.0; 3]), [-5.0, 4.0, 0.0], &in_plane, true),
    ] {
        let result = point(second, None);
        let (stated, unstated) = plane(&result, ELEMENT);
        assert!(!unstated);
        let stated = &stated[0];
        assert_eq!(
            relations(stated),
            roles(&[("whole", "coincident"), ("whole", "coordinates")])
        );
        near(vector(&stated["resolved"]), at);
        let measured = &stated["inputs"][1]["reference"]["value"];
        assert_eq!(relations(measured), roles(frame));
        assert_eq!(assumed(&result), open);
    }
    assert!(assumed(&point(Some([-1.0, 0.0, 0.0]), Some(40))));
}

/// A plane through a point and parallel to a plane has the frame of that plane
/// at the point.
#[test]
fn a_parallel_plane_passes_through_its_point() {
    let (ids, mut records) = coordinates(10, "LENGTH", &[1.0, 2.0, 3.0]);
    records.extend([
        element("GSMPlane"),
        NamedEntity::new(DEFINITION, "GSMPlaneOffsetPt")
            .one("RefPlane", XY_PLANE)
            .one("RefPoint", 40),
        xy_plane(),
        NamedEntity::new(40, "GSMPoint").one("TypeObject", 41),
        NamedEntity::new(41, "GSMPointCoord").list("Values", &ids),
    ]);
    let result = part(&[40, ELEMENT], records);
    let (stated, unstated) = plane(&result, ELEMENT);
    assert_eq!(
        relations(&stated),
        roles(&[("whole", "parallel"), ("whole", "coincident")])
    );
    near(vector(&stated["resolved"]["origin"]), [1.0, 2.0, 3.0]);
    near(vector(&stated["resolved"]["normal"]), [0.0, 0.0, 1.0]);
    near(vector(&stated["resolved"]["x_axis"]), [1.0, 0.0, 0.0]);
    assert!(!unstated && !assumed(&result) && !unplaced(&result));
}

/// A point at the center of an edge, and a plane with the normal of an equation
/// through a vertex, have a settled reading also without a position. The
/// constant of an equation has none.
#[test]
fn a_center_and_an_equation_through_a_point_are_settled() {
    let equation = || {
        NamedEntity::new(DEFINITION, "GSMPlaneEquation")
            .list("Ratio", &[20, 21, 22])
            .one("Length", 8)
    };
    for (class, definition, open) in [
        (
            "GSMPoint",
            NamedEntity::new(DEFINITION, "GSMPointCenter").one("Curve", 40),
            false,
        ),
        ("GSMPlane", equation().one("RefPoint", 41), false),
        ("GSMPlane", equation(), true),
    ] {
        let (_, mut records) = coordinates(20, "Real", &[0.0, 0.0, 1.0]);
        records.extend([
            element(class),
            definition,
            scalar(8, "LENGTH", 6.0),
            NamedEntity::new(40, "FeatureREDGE"),
            NamedEntity::new(41, "FeatureFVERTEX"),
        ]);
        let result = part(&[ELEMENT], records);
        assert_eq!(assumed(&result), open, "{class}");
        assert_eq!(unplaced(&result), !open, "{class}");
    }
}

/// A line between two points ends at them, or past them by its extensions.
#[test]
fn a_line_runs_between_two_points() {
    for (extension, end) in [(0.0, 7.0), (2.0, 9.0)] {
        let mut records = vec![
            element("GSMLine"),
            NamedEntity::new(DEFINITION, "GSMLinePtPt")
                .one("FirstPoint", 40)
                .one("SecondPoint", 41)
                .one("Length1", 8)
                .one("Length2", 9),
            scalar(8, "LENGTH", 0.0),
            scalar(9, "LENGTH", extension),
        ];
        for (point, definition, first, x) in [(40, 42, 20, 1.0), (41, 43, 30, 7.0)] {
            let (ids, values) = coordinates(first, "LENGTH", &[x, 0.0, 0.0]);
            records.extend(values);
            records.push(NamedEntity::new(point, "GSMPoint").one("TypeObject", definition));
            records.push(NamedEntity::new(definition, "GSMPointCoord").list("Values", &ids));
        }
        let result = part(&[40, 41, ELEMENT], records);
        let (curve, unstated) = feature(&result, ELEMENT);
        assert!(!unstated);
        let line = &curve["definition"]["value"];
        assert_eq!(
            relations(line),
            roles(&[
                ("whole", "coincident"),
                ("whole", "coincident"),
                ("whole", "limit"),
                ("whole", "limit"),
            ])
        );
        near(vector(&line["resolved"]["start"]), [1.0, 0.0, 0.0]);
        near(vector(&line["resolved"]["end"]), [end, 0.0, 0.0]);
        assert_eq!(assumed(&result), extension > 0.0);
    }
}

/// A point between two points has them in order. Where they are one point, it
/// lies at that point.
#[test]
fn a_point_between_a_point_and_itself_lies_at_it() {
    for (second, x, relation) in [(41, 3.0, "midway"), (40, 1.0, "coincident")] {
        let mut records = vec![
            element("GSMPoint"),
            NamedEntity::new(DEFINITION, "GSMPointBetween")
                .one("FirstPoint", 40)
                .one("SecondPoint", second)
                .one("Ratio", 8),
            scalar(8, "Real", 0.25),
        ];
        for (point, definition, first, x) in [(40, 42, 20, 1.0), (41, 43, 30, 9.0)] {
            let (ids, values) = coordinates(first, "LENGTH", &[x, 0.0, 0.0]);
            records.extend(values);
            records.push(NamedEntity::new(point, "GSMPoint").one("TypeObject", definition));
            records.push(NamedEntity::new(definition, "GSMPointCoord").list("Values", &ids));
        }
        let result = part(&[40, 41, ELEMENT], records);
        let (stated, unstated) = plane(&result, ELEMENT);
        assert!(!unstated);
        assert_eq!(relations(&stated[0]), roles(&[("whole", relation)]));
        near(vector(&stated[0]["resolved"]), [x, 0.0, 0.0]);
    }
}

/// An explicit axis is an axis of the frame of the part.
#[test]
fn a_pattern_runs_along_an_axis_of_the_part() {
    let result = part(
        &[20, ELEMENT],
        vec![
            NamedEntity::new(20, "Pad"),
            NamedEntity::new(ELEMENT, "CircPattern")
                .one("Direction", 9)
                .one("AngularNumber", 10),
            NamedEntity::new(9, "GSMAxisExplicit")
                .property("AxisReferenceNumber", Property::Integer(3)),
            NamedEntity::new(10, "Integer").stores(Stored::Integer(4)),
        ],
    );
    let (pattern, _) = feature(&result, ELEMENT);
    let axis = &pattern["layout"]["value"]["axis"]["inputs"][0];
    let pick = &axis["reference"]["value"]["picks"]["value"][0]["target"];
    assert_eq!(pick["kind"], "principal");
    assert_eq!(pick["value"]["entity"], "z_axis");
}

/// A definition that selects itself through its reference has no position.
#[test]
fn a_cycle_of_definitions_has_no_position() {
    let mut records = offset(0, xy_plane());
    records[1] = NamedEntity::new(DEFINITION, "GSMPlaneOffset")
        .one("RefPlane", 9)
        .one("Distance", 8);
    records.extend([
        NamedEntity::new(9, "GSMPlane").one("TypeObject", 10),
        NamedEntity::new(10, "GSMPlaneOffset")
            .one("RefPlane", ELEMENT)
            .one("Distance", 8),
    ]);
    let stream = named_part(&[ELEMENT, 9], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert!(plane(&result, ELEMENT).0["resolved"].is_null());
    assert!(unplaced(&result));
}

/// Point 40 at (1, 0, 0) and point 41 at (7, 0, 0).
fn two_points() -> Vec<NamedEntity> {
    let mut records = Vec::new();
    for (point, definition, first, x) in [(40, 42, 20, 1.0), (41, 43, 30, 7.0)] {
        let (ids, values) = coordinates(first, "LENGTH", &[x, 0.0, 0.0]);
        records.extend(values);
        records.push(NamedEntity::new(point, "GSMPoint").one("TypeObject", definition));
        records.push(NamedEntity::new(definition, "GSMPointCoord").list("Values", &ids));
    }
    records
}

/// A point between two points has a position where its definition stores no
/// reversal and no support.
#[test]
fn a_point_between_two_points_has_no_position_under_an_unread_operand() {
    let definition = || {
        NamedEntity::new(DEFINITION, "GSMPointBetween")
            .one("FirstPoint", 40)
            .one("SecondPoint", 41)
            .one("Ratio", 8)
    };
    for (definition, placed) in [
        (definition(), true),
        (
            definition().property("Orientation", Property::Integer(1)),
            false,
        ),
        (definition().one("Support", XY_PLANE), false),
    ] {
        let mut records = two_points();
        records.extend([
            element("GSMPoint"),
            definition,
            scalar(8, "Real", 0.25),
            xy_plane(),
        ]);
        let result = part(&[40, 41, ELEMENT], records);
        let (stated, unstated) = plane(&result, ELEMENT);
        assert_eq!(relations(&stated[0])[0].1, "midway");
        assert_eq!((unstated, unplaced(&result)), (!placed, !placed));
        if placed {
            near(vector(&stated[0]["resolved"]), [2.5, 0.0, 0.0]);
        } else {
            assert!(stated[0]["resolved"].is_null());
        }
    }
}

/// A line without two different ends has no position of its own. A plane
/// normal to it uses its direction.
#[test]
fn a_line_without_two_ends_is_unplaced() {
    for (end, bounded) in [(5.0, true), (0.0, false)] {
        let mut records = two_points();
        let (ratios, components) = coordinates(50, "Real", &[0.0, 0.0, 1.0]);
        records.extend(components);
        records.extend([
            element("GSMLine"),
            NamedEntity::new(DEFINITION, "GSMLinePtDir")
                .one("RefPoint", 40)
                .one("Direction", 9)
                .list("Values", &[10, 11]),
            NamedEntity::new(9, "GSMDirection")
                .one("RatioX", ratios[0])
                .one("RatioY", ratios[1])
                .one("RatioZ", ratios[2]),
            scalar(10, "LENGTH", 0.0),
            scalar(11, "LENGTH", end),
            NamedEntity::new(12, "GSMPlane").one("TypeObject", 13),
            NamedEntity::new(13, "GSMPlaneNormal")
                .one("Curve", ELEMENT)
                .one("RefPoint", 41),
        ]);
        let result = part(&[40, 41, ELEMENT, 12], records);
        let line = feature(&result, ELEMENT).0["definition"]["value"].clone();
        assert_eq!(line["resolved"].is_null(), !bounded);
        assert_eq!(unplaced(&result), !bounded);
        let (normal, _) = plane(&result, 12);
        near(vector(&normal["resolved"]["origin"]), [7.0, 0.0, 0.0]);
        near(vector(&normal["resolved"]["normal"]), [0.0, 0.0, 1.0]);
    }
}

/// A part with a point group 20 at (1, 2, 3) and a point group 30 at (4, 5, 6).
/// `tags` are the entity and the group of each result.
fn stored_part(records: Vec<NamedEntity>, tags: &[(u8, u8)]) -> EditableDecodeResult {
    let mut stream = named_part(&[ELEMENT], records);
    stream.extend(test_naming_report::tagged(12, tags));
    stream.extend(test_naming_report::segment(&e5_point_groups(&[
        (20, [1.0, 2.0, 3.0]),
        (30, [4.0, 5.0, 6.0]),
    ])));
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// An element without a definition lies at its stored geometry. Two results
/// with different geometry give no position, and neither does geometry of
/// another kind.
#[test]
fn stored_geometry_places_an_element_without_a_definition() {
    let isolated = |class| vec![element(class), NamedEntity::new(DEFINITION, "GSMInternal")];
    for tags in [&[(ELEMENT, 20)][..], &[(ELEMENT, 20), (ELEMENT, 20)]] {
        let result = stored_part(isolated("GSMPoint"), tags);
        let (stated, unstated) = plane(&result, ELEMENT);
        near(vector(&stated[0]["resolved"]), [1.0, 2.0, 3.0]);
        assert!(!unstated && !unplaced(&result) && !assumed(&result));
    }
    for (class, tags) in [
        ("GSMPoint", &[(ELEMENT, 20), (ELEMENT, 30)][..]),
        ("GSMPoint", &[(DEFINITION, 20)]),
        ("GSMPlane", &[(ELEMENT, 20)]),
    ] {
        let result = stored_part(isolated(class), tags);
        assert!(plane(&result, ELEMENT).1 && unplaced(&result));
    }
}

/// The position of an assumed definition gives way to the stored geometry, and
/// that of a settled definition does not.
#[test]
fn stored_geometry_ranks_between_a_settled_and_an_assumed_definition() {
    let (ids, _) = coordinates(50, "LENGTH", &[7.0, 8.0, 9.0]);
    for (definition, placed, open) in [
        (
            NamedEntity::new(DEFINITION, "GSMPointCoord").list("Values", &ids),
            [7.0, 8.0, 9.0],
            false,
        ),
        (
            NamedEntity::new(DEFINITION, "GSMPointBetween")
                .one("FirstPoint", 40)
                .one("SecondPoint", 41)
                .one("Ratio", 8),
            [1.0, 2.0, 3.0],
            true,
        ),
    ] {
        let mut records = two_points();
        records.extend([element("GSMPoint"), definition, scalar(8, "Real", 0.25)]);
        records.extend(coordinates(50, "LENGTH", &[7.0, 8.0, 9.0]).1);
        let result = stored_part(records, &[(ELEMENT, 20)]);
        near(vector(&plane(&result, ELEMENT).0[0]["resolved"]), placed);
        assert_eq!(assumed(&result), open);
    }
}

/// The mode of an axis system has one bit for each part that an element of the
/// list defines: the origin, X, Y, and Z.
#[test]
fn an_axis_system_lists_the_elements_of_its_mode() {
    let frame = |mode: u8, elements: &[u8]| {
        let (ids, mut records) = coordinates(
            20,
            "Real",
            &[1.0, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        );
        records.extend([
            NamedEntity::new(40, "GSMPoint"),
            xy_plane(),
            NamedEntity::new(ELEMENT, "AxisSystem")
                .list("_Coord", &ids)
                .list("_Elts", elements)
                .property("_Mode", Property::Integer(mode)),
        ]);
        let result = part(&[ELEMENT], records);
        let (frame, unstated) = plane(&result, ELEMENT);
        (relations(&frame), unstated)
    };
    let (origin, x, y, z) = (
        ("origin", "coordinates"),
        ("x_axis", "coordinates"),
        ("y_axis", "coordinates"),
        ("z_axis", "coordinates"),
    );
    for (mode, elements, expected) in [
        (0, &[][..], vec![origin, x, y, z]),
        (1, &[40], vec![("origin", "coincident"), x, y, z]),
        (8, &[XY_PLANE], vec![("whole", "parallel"), origin, x, y]),
        (
            0x15,
            &[40, XY_PLANE],
            vec![("origin", "coincident"), ("y_axis", "parallel"), x, z],
        ),
    ] {
        assert_eq!(frame(mode, elements), (roles(&expected), false));
    }
    assert!(frame(1, &[40, XY_PLANE]).1);
    assert!(frame(3, &[40]).1);
}

/// The inputs of the definitions that have no position rule.
#[test]
fn a_definition_states_the_elements_that_it_selects() {
    let on = ("whole", "coincident");
    for (class, definition, expected) in [
        (
            "GSMPlane",
            NamedEntity::new(DEFINITION, "GSMPlaneBetween")
                .one("Element1", XY_PLANE)
                .one("Element2", 40)
                .one("Ratio", 8),
            vec![("whole", "midway")],
        ),
        (
            "GSMPlane",
            NamedEntity::new(DEFINITION, "GSMPlane1Curve").one("Element1", 40),
            vec![on],
        ),
        (
            "GSMPoint",
            NamedEntity::new(DEFINITION, "GSMPointTangent")
                .one("Curve", 40)
                .one("Direction", XY_PLANE),
            vec![on, ("whole", "native")],
        ),
        (
            "GSMLine",
            NamedEntity::new(DEFINITION, "GSMLineAngle")
                .one("RefPoint", 40)
                .one("Support", XY_PLANE)
                .one("Curve", 41)
                .one("Angle", 9)
                .list("Values", &[10, 11]),
            vec![
                on,
                on,
                ("whole", "angle"),
                ("whole", "limit"),
                ("whole", "limit"),
            ],
        ),
    ] {
        let result = part(
            &[ELEMENT],
            vec![
                element(class),
                definition,
                xy_plane(),
                NamedEntity::new(40, "GSMPlane"),
                NamedEntity::new(41, "GSMLine"),
                scalar(8, "Real", 0.25),
                scalar(9, "ANGLE", 30.0),
                scalar(10, "LENGTH", 0.0),
                scalar(11, "LENGTH", 5.0),
            ],
        );
        let (stated, unstated) = feature(&result, ELEMENT);
        let construction = match class {
            "GSMLine" => &stated["definition"]["value"],
            "GSMPoint" => &stated["element"]["value"][0],
            _ => &stated["element"]["value"],
        };
        assert_eq!(relations(construction), roles(&expected));
        assert!(!unstated && assumed(&result));
    }
}

/// An axis line is its own definition.
#[test]
fn an_axis_line_is_the_axis_of_its_element() {
    let result = part(
        &[ELEMENT],
        vec![
            NamedEntity::new(ELEMENT, "GSMAxisLine").one("Element", 40),
            NamedEntity::new(40, "GSMRevol"),
        ],
    );
    let (stated, unstated) = feature(&result, ELEMENT);
    let line = &stated["definition"]["value"];
    assert_eq!(relations(line), roles(&[("whole", "axis_of")]));
    assert!(!unstated && assumed(&result));
}

/// An extremum is on its element, at the maximum or at the minimum of its
/// direction. A second direction stays unread.
#[test]
fn an_extremum_states_its_element_and_its_direction() {
    let (ratios, components) = coordinates(20, "Real", &[0.0, 0.0, 1.0]);
    let extremum = |more: fn(NamedEntity) -> NamedEntity| {
        let mut records = components.clone();
        records.extend([
            more(
                NamedEntity::new(ELEMENT, "GSMExtremum")
                    .one("Reference", XY_PLANE)
                    .one("Direction", 9)
                    .property("ExtremumType", Property::Integer(1)),
            ),
            NamedEntity::new(9, "GSMDirection")
                .one("RatioX", ratios[0])
                .one("RatioY", ratios[1])
                .one("RatioZ", ratios[2]),
            xy_plane(),
        ]);
        part(&[ELEMENT], records)
    };
    let result = extremum(|record| record);
    let (stated, unstated) = plane(&result, ELEMENT);
    assert!(!unstated);
    assert_eq!(
        relations(&stated[0]),
        roles(&[("whole", "coincident"), ("whole", "native")])
    );
    assert_eq!(
        stated[0]["inputs"][1]["role"]["relation"]["value"],
        "catia:maximum_along"
    );
    assert!(assumed(&result) && unplaced(&result));
    let result = extremum(|record| record.one("Direction2", 9));
    let (stated, unstated) = feature(&result, ELEMENT);
    assert!(unstated && stated["native_options"]["catia:Direction2"].is_object());
}

/// Each settled form of a definition, and the forms of its class that keep an
/// assumed reading.
#[test]
fn a_settled_definition_has_only_the_form_that_its_rule_states() {
    let direction = |kind: u8| {
        let (ratios, mut records) = coordinates(50, "Real", &[0.0, 0.0, 1.0]);
        records.push(
            NamedEntity::new(9, "GSMDirection")
                .one("RatioX", ratios[0])
                .one("RatioY", ratios[1])
                .one("RatioZ", ratios[2])
                .property("DirType", Property::Integer(kind)),
        );
        records
    };
    let is_assumed = |class: &'static str, definition: NamedEntity, kind: u8, ratio: f64| {
        let mut records = two_points();
        records.extend(direction(kind));
        records.extend([
            definition,
            scalar(8, "Real", ratio),
            scalar(10, "LENGTH", 2.0),
            scalar(11, "LENGTH", 5.0),
            NamedEntity::new(44, "GSMCurve"),
            NamedEntity::new(45, "GSMCurve"),
        ]);
        if class != "GSMExtremum" {
            records.push(element(class));
        }
        assumed(&part(&[40, 41, ELEMENT], records))
    };

    let normal = || {
        NamedEntity::new(DEFINITION, "GSMPlaneNormal")
            .one("Curve", 44)
            .one("RefPoint", 40)
    };
    assert!(!is_assumed("GSMPlane", normal(), 1, 0.0));
    assert!(!is_assumed("GSMPlane", normal().one("Ratio", 8), 1, 0.0));
    assert!(is_assumed("GSMPlane", normal().one("Ratio", 8), 1, 0.5));
    let at_ratio = NamedEntity::new(DEFINITION, "GSMPlaneNormal")
        .one("Curve", 44)
        .one("Ratio", 8);
    assert!(is_assumed("GSMPlane", at_ratio, 1, 0.0));

    let lines = NamedEntity::new(DEFINITION, "GSMPlane2Lines")
        .one("Element1", 44)
        .one("Element2", 45);
    assert!(!is_assumed("GSMPlane", lines, 1, 0.0));

    let line = || {
        NamedEntity::new(DEFINITION, "GSMLinePtDir")
            .one("RefPoint", 40)
            .one("Direction", 9)
            .list("Values", &[10, 11])
    };
    assert!(!is_assumed("GSMLine", line(), 1, 0.0));
    assert!(is_assumed("GSMLine", line(), 0, 0.0));
    let reversed = line().property("Orientation", Property::Integer(1));
    assert!(is_assumed("GSMLine", reversed, 1, 0.0));

    let extremum = |kind: Property| {
        NamedEntity::new(ELEMENT, "GSMExtremum")
            .one("Reference", 44)
            .one("Direction", 9)
            .property("ExtremumType", kind)
    };
    let maximum = || extremum(Property::Integer(1));
    assert!(!is_assumed("GSMExtremum", maximum(), 1, 0.0));
    assert!(is_assumed(
        "GSMExtremum",
        extremum(Property::MinusOne),
        1,
        0.0
    ));
    assert!(is_assumed("GSMExtremum", maximum(), 0, 0.0));
    let second = maximum().one("Direction2", 9);
    assert!(is_assumed("GSMExtremum", second, 1, 0.0));
}

/// The ends of a settled line lie at its two lengths from its point.
#[test]
fn a_line_along_components_has_its_two_lengths() {
    let (ratios, mut records) = coordinates(50, "Real", &[0.0, 0.0, 2.0]);
    records.extend(two_points());
    records.extend([
        element("GSMLine"),
        NamedEntity::new(DEFINITION, "GSMLinePtDir")
            .one("RefPoint", 40)
            .one("Direction", 9)
            .list("Values", &[10, 11]),
        NamedEntity::new(9, "GSMDirection")
            .one("RatioX", ratios[0])
            .one("RatioY", ratios[1])
            .one("RatioZ", ratios[2])
            .property("DirType", Property::Integer(1)),
        scalar(10, "LENGTH", 2.0),
        scalar(11, "LENGTH", 5.0),
    ]);
    let result = part(&[40, 41, ELEMENT], records);
    let line = feature(&result, ELEMENT).0["definition"]["value"].clone();
    near(vector(&line["resolved"]["start"]), [1.0, 0.0, 2.0]);
    near(vector(&line["resolved"]["end"]), [1.0, 0.0, 5.0]);
    assert!(!assumed(&result) && !unplaced(&result));
}
