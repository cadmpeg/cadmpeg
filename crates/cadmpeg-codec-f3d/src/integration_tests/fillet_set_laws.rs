// SPDX-License-Identifier: Apache-2.0
//! The sizes and the settings that a design states for the sets of a Fillet.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, scalar, wire};
use crate::test_support::fillet_set_fixture::{f3d_with_fillet, Law, Set};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

/// The document and the sets of its one Fillet, whose flags need no
/// assumption.
fn fillet(sets: &[Set]) -> (Value, Vec<Value>) {
    let (ir, stated, assumed) = decoded(sets);
    assert_eq!(assumed, 0);
    (ir, stated)
}

/// The document, the sets of its one Fillet, and the number of flags that are
/// read under an assumption.
fn decoded(sets: &[Set]) -> (Value, Vec<Value>, usize) {
    let bytes = f3d_with_fillet(&synthetic_geometry_smbh(), sets);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    assert!(
        !rows(&ir["design"]["features"]).is_empty(),
        "the generated design states no feature: {:#?}",
        result.report().losses
    );
    let mut fillets = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "fillet");
    let fillet = fillets
        .next()
        .unwrap_or_else(|| panic!("a fillet: {}", ir["design"]["features"]));
    assert!(fillets.next().is_none(), "one fillet");
    let stated = rows(&fillet["value"]["sets"]).to_vec();
    let assumed = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureFilletSetFlagAssumed.kind())
        .count();
    (ir, stated, assumed)
}

/// The size of `set`, in millimetres, and its profile.
fn assert_set(ir: &Value, set: &Value, kind: &str, sizes: &[f64], profile: &str) {
    let section = &set["section"];
    let size = &section["size"];
    assert_eq!(size["kind"], kind, "{set}");
    let stated = match kind {
        "offsets" => ["first", "second"]
            .map(|side| scalar(ir, &size["value"][side]))
            .to_vec(),
        "variable" => rows(&size["value"]["points"])
            .iter()
            .map(|point| scalar(ir, &point["value"]))
            .collect(),
        _ => vec![scalar(ir, &size["value"])],
    };
    assert_eq!(stated.len(), sizes.len(), "{set}");
    for (stated, expected) in stated.iter().zip(sizes) {
        assert!((stated - expected).abs() < 1e-9, "{stated}: {set}");
    }
    assert_eq!(section["profile"]["kind"], profile, "{set}");
}

fn offsets(reversed: bool) -> Set {
    Set {
        reversed,
        curvature_continuity: true,
        ..Set::new(Law::Offsets([0.2, 0.4]))
    }
}

#[test]
fn a_two_offset_set_keeps_its_offsets_and_its_continuity() {
    let (ir, sets) = fillet(&[offsets(false)]);
    assert_eq!(sets.len(), 1);
    assert_set(
        &ir,
        &sets[0],
        "offsets",
        &[2.0, 4.0],
        "curvature_continuous",
    );
}

#[test]
fn a_reversed_two_offset_set_exchanges_its_support_faces() {
    let (ir, sets) = fillet(&[offsets(true)]);
    assert_eq!(sets.len(), 1);
    assert_set(
        &ir,
        &sets[0],
        "offsets",
        &[4.0, 2.0],
        "curvature_continuous",
    );
}

#[test]
fn a_variable_set_with_one_midpoint_states_its_radii_and_its_continuity() {
    let (ir, sets) = fillet(&[Set::new(Law::Variable {
        ends: [0.1, 0.3],
        middle: vec![[0.5, 0.4]],
    })]);
    assert_eq!(sets.len(), 1);
    assert_set(&ir, &sets[0], "variable", &[1.0, 4.0, 3.0], "circular");
}

#[test]
fn an_inferred_flag_of_a_set_is_charged() {
    let variable = || Law::Variable {
        ends: [0.1, 0.2],
        middle: Vec::new(),
    };
    let continuous = |law| Set {
        curvature_continuity: true,
        ..Set::new(law)
    };
    for (set, kind, sizes, profile) in [
        (
            continuous(Law::Chord(0.2)),
            "chord",
            &[2.0][..],
            "curvature_continuous",
        ),
        (
            continuous(variable()),
            "variable",
            &[1.0, 2.0],
            "curvature_continuous",
        ),
        (
            Set {
                tangent_chain: false,
                ..Set::new(variable())
            },
            "variable",
            &[1.0, 2.0],
            "circular",
        ),
        (
            Set {
                curvature_continuity: false,
                ..offsets(false)
            },
            "offsets",
            &[2.0, 4.0],
            "circular",
        ),
        (
            Set {
                tangent_chain: false,
                ..offsets(false)
            },
            "offsets",
            &[2.0, 4.0],
            "curvature_continuous",
        ),
    ] {
        let (ir, sets, assumed) = decoded(&[set]);
        assert_set(&ir, &sets[0], kind, sizes, profile);
        assert_eq!(assumed, 1, "{kind}, {profile}");
    }
    let unchained = |law| Set {
        tangent_chain: false,
        ..Set::new(law)
    };
    fillet(&[unchained(Law::Radius(0.1))]);
    fillet(&[unchained(Law::Chord(0.2))]);
}

#[test]
fn a_set_keeps_its_continuity_where_its_padding_holds_bytes() {
    let (ir, sets) = fillet(&[Set {
        curvature_continuity: true,
        padding: 0x30,
        ..Set::new(Law::Radius(0.25))
    }]);
    assert_eq!(sets.len(), 1);
    assert_set(&ir, &sets[0], "radius", &[2.5], "curvature_continuous");
}

#[test]
fn one_fillet_states_the_law_of_each_of_its_sets() {
    let (ir, sets) = fillet(&[
        Set::new(Law::Radius(0.1)),
        Set::new(Law::Chord(0.2)),
        Set::new(Law::Variable {
            ends: [0.1, 0.2],
            middle: Vec::new(),
        }),
        offsets(true),
    ]);
    let [radius, chord, variable, reversed] = sets.as_slice() else {
        panic!("four sets: {sets:?}")
    };
    assert_set(&ir, radius, "radius", &[1.0], "circular");
    assert_set(&ir, chord, "chord", &[2.0], "circular");
    assert_set(&ir, variable, "variable", &[1.0, 2.0], "circular");
    assert_set(
        &ir,
        reversed,
        "offsets",
        &[4.0, 2.0],
        "curvature_continuous",
    );
}
