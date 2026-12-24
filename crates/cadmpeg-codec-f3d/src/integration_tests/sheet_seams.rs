// SPDX-License-Identifier: Apache-2.0
//! What a design states for a rip and for a corner closure.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{pick_records, rows, scalar, wire};
use crate::test_support::seam_fixture::{
    f3d_with_corner_closure, f3d_with_rip, CornerFrame, RipFrame, MEMBERS, PICKS,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const CUT: RipFrame = RipFrame {
    mode: 3,
    gap: Some(1.0),
    points: Some([([0.0, 35.0, 2.0], Some(5.0)), ([60.0, 0.0, 2.0], None)]),
    results: 1,
};
const FACE: RipFrame = RipFrame {
    mode: 1,
    gap: None,
    points: None,
    results: 0,
};

/// The design of `bytes`, its one sheet-metal operation, and the messages of
/// its losses.
fn decode(bytes: &[u8]) -> (Value, Option<Value>, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the generated design");
    let findings = cadmpeg_ir::validate_neutral(result.ir()).unwrap().findings;
    let refused = |message: &str| message.contains("Rip") || message.contains("CornerSeam");
    assert!(
        findings.iter().all(|finding| !refused(&finding.message)),
        "{findings:#?}"
    );
    let ir = wire(result.ir());
    let sheet = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .find(|operation| operation["kind"] == "sheet_metal")
        .map(|operation| operation["value"].clone());
    let losses = result.report().losses.iter();
    (ir, sheet, losses.map(|loss| loss.message.clone()).collect())
}

fn rip(frame: RipFrame) -> (Value, Option<Value>, Vec<String>) {
    decode(&f3d_with_rip(&synthetic_geometry_smbh(), frame))
}

fn corner(frame: CornerFrame) -> (Value, Option<Value>, Vec<String>) {
    decode(&f3d_with_corner_closure(&synthetic_geometry_smbh(), frame))
}

fn lost(losses: &[String], operand: &str) -> bool {
    losses.iter().any(|message| message.contains(operand))
}

#[test]
fn a_face_rip_removes_its_face() {
    let (_, sheet, _) = rip(FACE);
    let sheet = sheet.expect("a rip");
    assert_eq!(sheet["kind"]["kind"], "rip", "{sheet}");
    let rip = &sheet["kind"]["value"];
    assert_eq!(rip["kind"], "faces", "{sheet}");
    assert_eq!(pick_records(&rip["faces"]), [[u64::from(MEMBERS[0])]]);
}

#[test]
fn a_rip_between_points_states_its_line_and_its_centred_gap() {
    let (ir, sheet, losses) = rip(CUT);
    let sheet = sheet.expect("a rip");
    let rip = &sheet["kind"]["value"];
    assert_eq!(rip["kind"], "along", "{sheet}");
    assert_eq!(rip["width"]["kind"], "gap", "{sheet}");
    assert_eq!(rip["width"]["side"], "centered", "{sheet}");
    assert!((scalar(&ir, &rip["width"]["gap"]) - 1.0).abs() < 1e-9);
    let path = &rip["path"];
    assert_eq!(path["kind"], "line", "{sheet}");
    assert_eq!(pick_records(&path["face"]), [[u64::from(MEMBERS[0])]]);
    for (end, at, pick, relation) in [
        ("from", [0.0, 35.0, 2.0], PICKS[0], "at_parameter"),
        ("to", [60.0, 0.0, 2.0], PICKS[1], "coincident"),
    ] {
        let point = &path[end];
        for (axis, expected) in ["x", "y", "z"].into_iter().zip(at) {
            let stated = point["resolved"][axis].as_f64().expect("a coordinate");
            assert!((stated - expected).abs() < 1e-9, "{point}");
        }
        let input = &point["inputs"][0];
        assert_eq!(input["role"]["relation"]["kind"], relation, "{point}");
        let picked = pick_records(&input["reference"]["value"]);
        assert_eq!(picked, [[u64::from(pick)]]);
    }
    let offset = &path["from"]["inputs"][0]["value"];
    assert_eq!(offset["kind"], "length", "{path}");
    assert!((scalar(&ir, &offset["value"]) - 5.0).abs() < 1e-9);
    assert!(path["to"]["inputs"][0]["value"].is_null(), "{path}");
    assert!(lost(&losses, "the end of the edge"), "{losses:?}");
}

#[test]
fn a_rip_outside_its_grammar_is_not_read() {
    for frame in [
        RipFrame { mode: 2, ..CUT },
        RipFrame { mode: 1, ..CUT },
        RipFrame { mode: 3, ..FACE },
        RipFrame { gap: None, ..CUT },
    ] {
        let (_, sheet, _) = rip(frame);
        let typed = sheet.is_some_and(|sheet| sheet["kind"]["kind"] == "rip");
        assert!(!typed);
    }
}

#[test]
fn a_corner_closure_states_its_edges_its_gap_and_its_rule() {
    for (extended, gap, bend_transition) in [
        (false, None, 0),
        (true, Some(0.7), 1),
        (false, Some(0.4), 2),
    ] {
        let (ir, sheet, losses) = corner(CornerFrame {
            bend_transition,
            gap,
            extended,
            ..CornerFrame::PLAIN
        });
        let sheet = sheet.expect("a corner closure");
        assert_eq!(sheet["kind"]["kind"], "corner_seam", "{sheet}");
        let seam = &sheet["kind"]["value"];
        let corners = rows(&seam["corners"]);
        assert_eq!(corners.len(), 1, "{sheet}");
        for (edge, member) in MEMBERS.into_iter().enumerate() {
            assert_eq!(pick_records(&corners[0][edge]), [[u64::from(member)]]);
        }
        assert_eq!(seam["seam"]["kind"], "native", "{sheet}");
        assert!(seam["relief"].is_null(), "{sheet}");
        assert_eq!(seam["rule"], ir["design"]["sheet_metal_rules"][0]["id"]);
        let options = &sheet["native_options"];
        assert_eq!(options["f3d:corner_closure_type"]["value"]["value"], 1);
        let transition = &options["f3d:corner_bend_transition"]["value"]["value"];
        assert_eq!(*transition, bend_transition, "{options}");
        let stated = &options["f3d:corner_closure_gap"];
        assert_eq!(stated.is_object(), gap.is_some(), "{options}");
        if let Some(gap) = gap {
            assert!((scalar(&ir, &stated["value"]) - gap).abs() < 1e-9);
        }
        assert!(lost(&losses, "the form of the seam"), "{losses:?}");
        assert_eq!(lost(&losses, "the bend transition"), bend_transition != 0);
    }
}

#[test]
fn a_corner_closure_states_the_relief_that_replaces_that_of_its_rule() {
    for (shape, size, kind) in [
        (1, Some(6.0), "square"),
        (2, None, "tear"),
        (3, None, "trim_to_bend"),
        (0, Some(4.0), "native"),
    ] {
        let (ir, sheet, losses) = corner(CornerFrame {
            relief: Some((shape, size)),
            ..CornerFrame::PLAIN
        });
        let sheet = sheet.expect("a corner closure");
        let relief = &sheet["kind"]["value"]["relief"];
        assert_eq!(relief["kind"], kind, "{sheet}");
        let options = &sheet["native_options"];
        let native = kind == "native";
        assert_eq!(lost(&losses, "the shape of the corner relief"), native);
        assert_eq!(options["f3d:corner_relief_shape"].is_object(), native);
        if let Some(size) = size {
            let stated = if native {
                &options["f3d:corner_relief_size"]["value"]
            } else {
                &relief["value"]["width"]
            };
            assert!((scalar(&ir, stated) - size).abs() < 1e-9, "{sheet}");
        }
    }
}

#[test]
fn a_corner_closure_outside_its_grammar_is_not_read() {
    for frame in [
        CornerFrame {
            edges: 3,
            ..CornerFrame::PLAIN
        },
        CornerFrame {
            relief: Some((2, None)),
            relief_version: 2,
            ..CornerFrame::PLAIN
        },
    ] {
        let (_, sheet, _) = corner(frame);
        let typed = sheet.is_some_and(|sheet| sheet["kind"]["kind"] == "corner_seam");
        assert!(!typed);
    }
}
