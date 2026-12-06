// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of thin-wall Extrudes: a closed slot profile with each
//! wall location, a symmetric extent, a two-sided extent with a wall of its
//! own on each side, a face-target extent, and a thin Extrude edited back to
//! solid; closed square profiles drawn in each sense; and an open L chain on
//! sketches of three frames.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{operation, picks, rows, scalar, wire};
use crate::F3dCodec;

fn decoded(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The one Extrude of the design and its feature.
fn extrude(ir: &Value) -> (&Value, &Value) {
    let mut extrudes = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "extrude");
    let feature = extrudes.next().expect("an Extrude");
    assert!(extrudes.next().is_none(), "one Extrude");
    (feature, operation(feature, "extrude"))
}

/// The one thin Extrude of the design and its feature.
fn thin_extrude(ir: &Value) -> (&Value, &Value) {
    let mut thin = rows(&ir["design"]["features"]).iter().filter(|feature| {
        let operation = &feature["definition"]["operation"];
        operation["kind"] == "extrude" && operation["value"]["output"]["body"]["kind"] == "thin"
    });
    let feature = thin.next().expect("a thin Extrude");
    assert!(thin.next().is_none(), "one thin Extrude");
    (feature, operation(feature, "extrude"))
}

/// The record of `id` in the design arena `arena`.
fn record<'a>(ir: &'a Value, arena: &str, id: &Value) -> &'a Value {
    rows(&ir["design"][arena])
        .iter()
        .find(|record| record["id"] == *id)
        .unwrap_or_else(|| panic!("{arena} record {id}"))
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

/// A wall thickness: its kind, its side, and its value in millimetres.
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

/// An Extrude edited from thin back to solid keeps a wall location and owns
/// no wall parameter, so it is solid.
#[test]
fn a_thin_extrude_edited_back_to_solid_is_solid() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/thin_extrude_off.f3d"
    ));
    let (feature, extrude) = extrude(&ir);
    assert_eq!(extrude["output"]["body"]["kind"], "solid", "{extrude}");
    assert!(feature["unstated"].is_null(), "{feature}");
}

/// The walls of closed square profiles drawn in each sense lie inside the
/// region at Side1 and outside it at Side2, with or without a hole.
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

/// An open L chain drawn from (0, 0) through (20, 0) to (20, 10) in the
/// sketch's own frame has its Side1 wall on the left and its Side2 wall on the
/// right, seen looking against the sketch normal, on the XY plane, on the XZ
/// plane, and on a face whose normal is -Z.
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

/// A one-sided Extrude to a face reads the wall block after its target
/// payload: Side1 lies inside the slot.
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
