// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of thin-wall Extrudes of one closed slot profile: one
//! side with each wall location, a symmetric extent, a two-sided extent with
//! a wall of its own on each side, and a thin Extrude edited back to solid.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{operation, rows, scalar, wire};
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
