// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of thin-wall Extrudes: a closed slot profile with each
//! wall location, a symmetric extent, a two-sided extent with a wall of its
//! own on each side, a face-target extent, and a thin Extrude edited back to
//! solid; closed square profiles drawn in each sense; an open L chain on
//! sketches of three frames; and open chains of lines and arcs that close
//! their chord on either side.

use std::io::Cursor;

use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};
use serde_json::Value;

use super::configuration_wire::replaced;
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::test_support::design_facts::{operation, picks, rows, scalar, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::zip_fixture::with_scan;
use crate::F3dCodec;

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file")
}

fn decoded(bytes: &[u8]) -> Value {
    validated_wire(decode(bytes).ir())
}

fn validated_wire(ir: &cadmpeg_ir::CadIr) -> Value {
    let validation = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(ir)
}

fn extrude(ir: &Value) -> (&Value, &Value) {
    let mut extrudes = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "extrude");
    let feature = extrudes.next().expect("an Extrude");
    assert!(extrudes.next().is_none(), "one Extrude");
    (feature, operation(feature, "extrude"))
}

fn thin_extrude(ir: &Value) -> (&Value, &Value) {
    let mut thin = rows(&ir["design"]["features"]).iter().filter(|feature| {
        let operation = &feature["definition"]["operation"];
        operation["kind"] == "extrude" && operation["value"]["output"]["body"]["kind"] == "thin"
    });
    let feature = thin.next().expect("a thin Extrude");
    assert!(thin.next().is_none(), "one thin Extrude");
    (feature, operation(feature, "extrude"))
}

fn record<'a>(ir: &'a Value, arena: &str, id: &Value) -> &'a Value {
    let key = id
        .as_str()
        .unwrap_or_else(|| panic!("{arena} record id is not a string: {id}"));
    cadmpeg_test_support::wire::row(&ir["design"][arena], "id", key)
}

fn vector(value: &Value) -> [f64; 3] {
    ["x", "y", "z"].map(|axis| value[axis].as_f64().expect("coordinate"))
}

fn point(value: &Value) -> [f64; 2] {
    ["u", "v"].map(|axis| value[axis].as_f64().expect("coordinate"))
}

fn near<const N: usize>(stated: [f64; N], expected: [f64; N]) -> bool {
    stated
        .iter()
        .zip(expected)
        .all(|(stated, expected)| (stated - expected).abs() < 1e-9)
}

fn wall(ir: &Value, thickness: &Value) -> (String, Option<String>, f64) {
    let kind = thickness["kind"]
        .as_str()
        .expect("thickness kind")
        .to_owned();
    match kind.as_str() {
        "one_side" => (
            kind,
            thickness["value"]["side"]["kind"]
                .as_str()
                .map(str::to_owned),
            scalar(ir, &thickness["value"]["value"]),
        ),
        "symmetric" => (kind, None, scalar(ir, &thickness["value"])),
        other => panic!("thickness of kind {other}"),
    }
}

#[test]
fn a_thin_extrude_states_the_wall_of_each_side() {
    let one = |side: &str, value| ("one_side".to_owned(), Some(side.to_owned()), value);
    let center = |value| ("symmetric".to_owned(), None, value);
    for (bytes, thickness, start) in [
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_inside.f3d")[..],
            one("inside", 1.0),
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_center.f3d")[..],
            center(1.0),
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_outside.f3d")[..],
            one("outside", 1.0),
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_symmetric.f3d")[..],
            one("inside", 1.0),
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_two_sided.f3d")[..],
            one("inside", 1.0),
            Some(one("outside", 2.0)),
        ),
    ] {
        let ir = decoded(bytes);
        let (feature, extrude) = extrude(&ir);
        let body = &extrude["output"]["body"];
        assert_eq!(body["kind"], "thin", "{extrude}");
        let stated = wall(&ir, &body["thickness"]);
        assert!(
            stated.0 == thickness.0
                && stated.1 == thickness.1
                && (stated.2 - thickness.2).abs() < 1e-9,
            "{stated:?}, expected {thickness:?}: {extrude}"
        );
        let second = body.get("start").map(|start| wall(&ir, start));
        match (&second, &start) {
            (None, None) => {}
            (Some(second), Some(start)) => assert!(
                second.0 == start.0 && second.1 == start.1 && (second.2 - start.2).abs() < 1e-9,
                "{second:?}, expected {start:?}: {extrude}"
            ),
            _ => panic!("start wall {second:?}, expected {start:?}: {extrude}"),
        }
        assert!(extrude["native_options"]
            .as_object()
            .is_none_or(|options| !options.keys().any(|key| key.contains("Wall"))));
        assert!(feature["unstated"].is_null(), "{feature}");
    }
}

#[test]
fn a_thin_extrude_in_an_archive_states_its_wall() {
    for (document, side, start) in [
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_center.f3d")[..],
            None,
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_side2.f3d")[..],
            Some("right"),
            None,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_two_sided.f3d")[..],
            Some("inside"),
            Some("outside"),
        ),
    ] {
        let ir = decoded(&f3z_archive("root.f3d", &[("root.f3d", document)]));
        let (feature, extrude) = thin_extrude(&ir);
        let body = &extrude["output"]["body"];
        let stated = wall(&ir, &body["thickness"]);
        assert!(
            stated.1.as_deref() == side && (stated.2 - 1.0).abs() < 1e-9,
            "{stated:?}, expected {side:?}: {extrude}"
        );
        let second = body.get("start").map(|start| wall(&ir, start));
        assert!(
            second.as_ref().and_then(|second| second.1.as_deref()) == start
                && second.is_none_or(|second| (second.2 - 2.0).abs() < 1e-9),
            "{extrude}"
        );
        assert!(feature["unstated"].is_null(), "{feature}");
    }
}

/// `document` with the byte before the measurement word of its Extrude set to
/// `flag`.
fn with_wall_block_flag(document: &[u8], flag: u8) -> Vec<u8> {
    let scopes = f3d_native(decode(document).ir()).design_parameter_scopes;
    let mut walls = scopes.iter().filter_map(|scope| match scope.payload() {
        DesignScopePayload::Extrude(Some(extrude)) => extrude.extrude_walls,
        _ => None,
    });
    let thin_at = usize::try_from(walls.next().expect("a wall block").thin_offset).unwrap();
    assert!(walls.next().is_none(), "one wall block");
    with_scan(document, |scan| {
        let entry = scan
            .entries
            .iter()
            .find(|entry| {
                scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
            })
            .expect("a Design stream");
        let mut stream = scan.entry_bytes(&entry.name).unwrap().to_vec();
        assert_eq!(stream[thin_at - 5..thin_at], [0; 5]);
        stream[thin_at - 5] = flag;
        replaced(document, &entry.name, &stream)
    })
}

fn flag_charges(result: &DecodeResult) -> usize {
    let code = F3dLossCode::FeatureExtrudeWallBlockFlagAssumed.kind();
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code == code).count()
}

#[test]
fn a_solid_extrude_behind_a_set_flag_byte_is_solid() {
    let document = include_bytes!("../../../../corpus/f3d/thin_extrude_off.f3d");
    let result = decode(&with_wall_block_flag(document, 1));
    let ir = validated_wire(result.ir());
    let (_, extrude) = extrude(&ir);
    assert_eq!(extrude["output"]["body"]["kind"], "solid", "{extrude}");
    assert_eq!(flag_charges(&result), 0);
}

#[test]
fn a_wall_block_behind_a_set_flag_byte_keeps_its_meaning() {
    let document = &include_bytes!("../../../../corpus/f3d/thin_extrude_center.f3d")[..];
    for (flag, read, charged) in [(0, true, false), (1, true, true), (2, false, false)] {
        let result = decode(&with_wall_block_flag(document, flag));
        let ir = validated_wire(result.ir());
        let (_, extrude) = thin_extrude(&ir);
        let thickness = &extrude["output"]["body"]["thickness"];
        if read {
            let stated = wall(&ir, thickness);
            assert!(
                stated.0 == "symmetric" && (stated.2 - 1.0).abs() < 1e-9,
                "{flag}: {extrude}"
            );
        } else {
            assert_eq!(thickness["kind"], "native", "{flag}: {extrude}");
        }
        assert_eq!(flag_charges(&result), usize::from(charged), "{flag}");
    }
}

#[test]
fn a_thin_extrude_edited_back_to_solid_is_solid() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/thin_extrude_off.f3d"
    ));
    let (feature, extrude) = extrude(&ir);
    assert_eq!(extrude["output"]["body"]["kind"], "solid", "{extrude}");
    assert!(feature["unstated"].is_null(), "{feature}");
}

#[test]
fn a_closed_profile_puts_side_one_inside_in_either_sense() {
    for (bytes, side) in [
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_square_hole_ccw_side1.f3d")[..],
            "inside",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_square_hole_ccw_side2.f3d")[..],
            "outside",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_square_cw_side1.f3d")[..],
            "inside",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_square_cw_side2.f3d")[..],
            "outside",
        ),
    ] {
        let ir = decoded(bytes);
        let (feature, extrude) = thin_extrude(&ir);
        let stated = wall(&ir, &extrude["output"]["body"]["thickness"]);
        assert!(
            stated.0 == "one_side"
                && stated.1.as_deref() == Some(side)
                && (stated.2 - 1.0).abs() < 1e-9,
            "{stated:?}, expected {side}: {extrude}"
        );
        assert!(feature["unstated"].is_null(), "{feature}");
    }
}

#[test]
fn an_open_chain_puts_side_one_on_the_left() {
    let xy = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let xz = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let face = [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];
    for (bytes, frame, side) in [
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_side1.f3d")[..],
            xy,
            "left",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_side2.f3d")[..],
            xy,
            "right",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_xz_side1.f3d")[..],
            xz,
            "left",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_xz_side2.f3d")[..],
            xz,
            "right",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_face_side1.f3d")[..],
            face,
            "left",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_face_side2.f3d")[..],
            face,
            "right",
        ),
    ] {
        let ir = decoded(bytes);
        let (_, extrude) = thin_extrude(&ir);
        assert_eq!(
            extrude["direction"]["reversed"]["value"], false,
            "{extrude}"
        );
        let picks = picks(&extrude["profile"]);
        let lines: Vec<[[f64; 2]; 2]> = picks
            .iter()
            .map(|pick| {
                assert_eq!(pick["target"]["kind"], "sketch_entity", "{pick}");
                let entity = record(&ir, "sketch_entities", &pick["target"]["value"]);
                let line = &entity["definition"]["value"]["value"];
                [point(&line["start"]), point(&line["end"])]
            })
            .collect();
        assert!(
            lines.len() == 2
                && near(lines[0][0], [0.0, 0.0])
                && near(lines[0][1], [20.0, 0.0])
                && near(lines[1][0], [20.0, 0.0])
                && near(lines[1][1], [20.0, 10.0]),
            "{lines:?}"
        );
        let entity = record(&ir, "sketch_entities", &picks[0]["target"]["value"]);
        let resolved = &record(&ir, "sketches", &entity["sketch"])["plane"]["resolved"];
        assert!(
            near(vector(&resolved["x_axis"]), frame[0])
                && near(vector(&resolved["z_axis"]), frame[1]),
            "{resolved}"
        );
        let stated = wall(&ir, &extrude["output"]["body"]["thickness"]);
        assert!(
            stated.0 == "one_side"
                && stated.1.as_deref() == Some(side)
                && (stated.2 - 1.0).abs() < 1e-9,
            "{stated:?}, expected {side}: {extrude}"
        );
        assert!(extrude["native_options"]
            .as_object()
            .is_none_or(|options| !options.keys().any(|key| key.contains("wall"))));
    }
}

#[test]
fn a_face_target_thin_extrude_states_its_wall() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/thin_extrude_to_object.f3d"
    ));
    let (_, extrude) = thin_extrude(&ir);
    let stated = wall(&ir, &extrude["output"]["body"]["thickness"]);
    assert!(
        stated.0 == "one_side"
            && stated.1.as_deref() == Some("inside")
            && (stated.2 - 1.0).abs() < 1e-9,
        "{stated:?}: {extrude}"
    );
    assert!(extrude["native_options"]
        .as_object()
        .is_none_or(|options| !options.keys().any(|key| key.contains("Wall"))));
}

/// The target face of the same Extrude stores the face-extend option 1.
#[test]
fn a_face_target_thin_extrude_ends_at_the_extended_face() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/thin_extrude_to_object.f3d"
    ));
    let (_, extrude) = thin_extrude(&ir);
    let end = &extrude["span"]["end"];
    assert_eq!(end["kind"], "to_geometry", "{extrude}");
    assert_eq!(end["value"]["extend"]["value"], true, "{extrude}");
    assert!(extrude["native_options"]["f3d:extent_word"].is_null());
}

const BOX_TOLERANCE: f64 = 1e-6;

fn within(stated: [f64; 3], expected: [f64; 3]) -> bool {
    stated
        .iter()
        .zip(expected)
        .all(|(stated, expected)| (stated - expected).abs() <= BOX_TOLERANCE)
}

type Run = [([f64; 2], [f64; 2]); 2];

fn run(definition: &Value) -> Run {
    let curve = &definition["value"]["value"];
    match definition["value"]["kind"].as_str() {
        Some("line") => {
            let (start, end) = (point(&curve["start"]), point(&curve["end"]));
            let length = (end[0] - start[0]).hypot(end[1] - start[1]);
            let tangent = [(end[0] - start[0]) / length, (end[1] - start[1]) / length];
            [(start, tangent), (end, tangent)]
        }
        Some("arc") => {
            let center = point(&curve["center"]);
            let radius = curve["radius"].as_f64().expect("radius");
            let at = |angle: &Value| {
                let angle = angle.as_f64().expect("angle");
                (
                    [
                        center[0] + radius * angle.cos(),
                        center[1] + radius * angle.sin(),
                    ],
                    [-angle.sin(), angle.cos()],
                )
            };
            [at(&curve["start"]), at(&curve["end"])]
        }
        other => panic!("profile curve of kind {other:?}"),
    }
}

fn wall_box(
    ir: &Value,
    extrude: &Value,
    side: &str,
    thickness: f64,
    distance: f64,
) -> ([f64; 3], [f64; 3]) {
    let picks = picks(&extrude["profile"]);
    let mut end: Option<[f64; 2]> = None;
    let mut corners = Vec::new();
    let sense = match side {
        "left" => 1.0,
        "right" => -1.0,
        other => panic!("side {other}"),
    };
    for pick in picks {
        let entity = record(ir, "sketch_entities", &pick["target"]["value"]);
        let [start, finish] = run(&entity["definition"]);
        let [start, finish] = match end {
            Some(end) if !near(start.0, end) => {
                assert!(near(finish.0, end), "{entity}");
                let back = |(at, tangent): ([f64; 2], [f64; 2])| (at, tangent.map(|t| -t));
                [back(finish), back(start)]
            }
            _ => [start, finish],
        };
        end = Some(finish.0);
        for (at, tangent) in [start, finish] {
            corners.push(at);
            corners.push([
                at[0] - sense * thickness * tangent[1],
                at[1] + sense * thickness * tangent[0],
            ]);
        }
    }
    let entity = record(ir, "sketch_entities", &picks[0]["target"]["value"]);
    let frame = &record(ir, "sketches", &entity["sketch"])["plane"]["resolved"];
    let [origin, x, y, z] = ["origin", "x_axis", "y_axis", "z_axis"].map(|key| vector(&frame[key]));
    let sweep = if extrude["direction"]["reversed"]["value"] == true {
        -distance
    } else {
        distance
    };
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for [u, v] in corners {
        for h in [0.0, sweep] {
            for axis in 0..3 {
                let at = origin[axis] + u * x[axis] + v * y[axis] + h * z[axis];
                min[axis] = min[axis].min(at);
                max[axis] = max[axis].max(at);
            }
        }
    }
    (min, max)
}

fn body_box(ir: &cadmpeg_ir::CadIr) -> ([f64; 3], [f64; 3]) {
    let boxes = cadmpeg_measure::body_boxes(ir).expect("the box pass completes");
    let [body] = boxes.as_slice() else {
        panic!("one body box");
    };
    let measured = body
        .vertex_box()
        .as_ref()
        .and_then(|vertices| vertices.measured())
        .expect("a measured vertex box");
    let corner = |at: cadmpeg_ir::scalar::FinitePoint3| {
        let at = at.get();
        [at.x, at.y, at.z]
    };
    (corner(measured.value().min), corner(measured.value().max))
}

#[test]
fn an_open_chain_puts_side_one_on_the_side_that_its_chord_closes() {
    for (bytes, side, min, max) in [
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_far_end_side1.f3d")[..],
            "right",
            [0.0, 0.0, 0.0],
            [20.0, 10.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_opposed_side1.f3d")[..],
            "left",
            [0.0, 0.0, 0.0],
            [20.0, 10.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_arc_side1.f3d")[..],
            "left",
            [0.0, 0.0, 0.0],
            [20.0, 20.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_arc_side2.f3d")[..],
            "right",
            [0.0, -1.0, 0.0],
            [21.0, 20.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_line_side1.f3d")[..],
            "left",
            [0.0, 0.0, 0.0],
            [20.0, 1.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_line_reversed_side1.f3d")[..],
            "left",
            [0.0, -1.0, 0.0],
            [20.0, 0.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_u_far_end_side1.f3d")[..],
            "right",
            [0.0, 0.0, 0.0],
            [20.0, 10.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_xz_far_end_side1.f3d")[..],
            "right",
            [0.0, 0.0, -10.0],
            [20.0, 5.0, 0.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_s_far_end_side1.f3d")[..],
            "left",
            [0.0, -1.0, 0.0],
            [20.0, 10.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_chord_crossing_side1.f3d")[..],
            "left",
            [0.0, 0.0, 0.0],
            [41.0, 11.0, 5.0],
        ),
        (
            &include_bytes!(
                "../../../../corpus/f3d/thin_extrude_open_chord_crossing_mirrored_side1.f3d"
            )[..],
            "right",
            [0.0, -11.0, 0.0],
            [41.0, 0.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/thin_extrude_open_chord_crossing_z_side1.f3d")
                [..],
            "right",
            [0.0, -1.0, 0.0],
            [40.0, 10.0, 5.0],
        ),
    ] {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        let ir = validated_wire(result.ir());
        let (_, extrude) = thin_extrude(&ir);
        let stated = wall(&ir, &extrude["output"]["body"]["thickness"]);
        assert!(
            stated.0 == "one_side"
                && stated.1.as_deref() == Some(side)
                && (stated.2 - 1.0).abs() < 1e-9,
            "{stated:?}, expected {side}: {extrude}"
        );
        let walled = wall_box(&ir, extrude, side, 1.0, 5.0);
        let measured = body_box(result.ir());
        for (name, (low, high)) in [("stated wall", walled), ("measured body", measured)] {
            assert!(
                within(low, min) && within(high, max),
                "{name} box {low:?}..{high:?}, expected {min:?}..{max:?}"
            );
        }
    }
}
