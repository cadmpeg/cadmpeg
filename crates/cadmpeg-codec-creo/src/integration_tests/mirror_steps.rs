// SPDX-License-Identifier: Apache-2.0
//! A mirrored copy from the bytes of a part to its design.

use super::{assert_valid, decode};
use crate::loss::CreoLossCode;
use crate::test_support::{
    build_prt, complete_datum_plane_payload, datum_plane_payload, test_design as design,
};
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::PatternSeeds;
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks};
use cadmpeg_test_support::EditableDecodeResult;

const TOLERANCE: f64 = 1.0e-9;

fn targets<O: MemberOrder + std::fmt::Debug>(picks: &Picks<O>) -> Vec<&PickTarget> {
    match picks {
        Picks::Named(picks) => picks.as_slice().iter().map(|pick| &pick.target).collect(),
        picks => panic!("named picks: {picks:?}"),
    }
}

/// A positional coordinate: `18` is zero, and `2f` and `48` head the two bytes
/// after the sign and exponent byte of a positive and a negative double.
fn coordinate(value: f64) -> Vec<u8> {
    let [first, second, third, rest @ ..] = value.abs().to_be_bytes();
    if value == 0.0 {
        return vec![0x18];
    }
    assert_eq!((first, rest), (0x40, [0; 5]));
    vec![if value > 0.0 { 0x2f } else { 0x48 }, second, third]
}

fn face(id: u8, feature: u8, y: f64) -> Vec<u8> {
    let mut row = vec![id, 0x22, feature, 1, 0, 0];
    row.extend(
        [-2.0, -6.0, 2.0, 3.0, -2.0, y, -3.0, 2.0, y, 6.0]
            .map(coordinate)
            .concat(),
    );
    row.extend_from_slice(b"\xe3\x0f\x18\xe6\x0f\x18\x10\x18\x18");
    row.extend(coordinate(y));
    row.extend_from_slice(b"\x18\xe3");
    row
}

/// Feature 9 copies feature 7 about datum plane 4 of feature 1, the plane
/// `y = 0`. `status` lists the steps.
fn part(status: &[u8]) -> EditableDecodeResult {
    let reflection = b"\x0f\x18\xe5\x10\x18\xe5\x0f\x18\xe5";
    copied(status, complete_datum_plane_payload(), reflection)
}

/// Feature 9 copies feature 7 by `reflection`, and `datums` holds datum plane 4
/// of feature 1.
fn copied(status: &[u8], datums: Vec<u8>, reflection: &[u8]) -> EditableDecodeResult {
    let visible = [
        b"srf_array\0\xf8\x02".to_vec(),
        face(11, 7, 3.0),
        face(12, 9, -3.0),
    ]
    .concat();
    let identity = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5".as_slice();
    let record = [
        b"\xe3\x09\xf6\x02\xe1\xe3".as_slice(),
        reflection,
        b"\xf6\0\xf8\x02\xf7\x0b\xfb\xe3\xf7\x0c\x62\x18\xf6\xf6\x04\xf6\0\0\x01\0",
        b"\xf8\x02\xf7\x0b\xfb\xe3\xf7\x0c\x01\xf6\0",
        identity,
        b"\xf1\xf7\x0b\xe3\x14\xf6\0",
        reflection,
        b"\xf2\xe3\xc0\xab\xcd\xe3\x07\xe1\0\0\xe1",
    ]
    .concat();
    decode(build_prt(
        "c",
        &[
            ("VisibGeom", visible),
            ("ActDatums", datums),
            ("FeatDefs", record),
            ("MdlStatus", status.to_vec()),
        ],
    ))
}

fn charged(result: &EditableDecodeResult, code: CreoLossCode) -> Vec<Option<&str>> {
    let losses = result.report().losses.iter();
    losses
        .filter(|note| note.code == code.kind())
        .map(|note| note.entity.as_deref())
        .collect()
}

const STATUS: &[u8] = b"Datum Plane id 1\0Protrusion id 7\0Protrusion id 9\0";

/// Feature 9 mirrors feature 7 about datum feature 1, through the origin and
/// with `normal` or its opposite. The mirror is an assumption.
fn assert_mirror(result: &EditableDecodeResult, expected: [f64; 3]) {
    let ir = result.ir();
    let FeatureOperation::Pattern(pattern) = &design::feature(ir, 9).definition.operation else {
        panic!("a pattern: {:#?}", design::feature(ir, 9));
    };
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("a seed feature: {:#?}", pattern.seeds);
    };
    let source = design::feature(ir, 7).id.clone();
    assert_eq!(
        targets(&features.picks),
        [&PickTarget::FeatureResult(source)]
    );
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("a mirror: {:#?}", pattern.layout);
    };
    let plane = mirror.plane.resolved.as_ref().expect("mirror plane");
    let origin = plane.origin.get();
    let normal = plane.normal.as_raw();
    let along = |[x, y, z]: [f64; 3]| x * expected[0] + y * expected[1] + z * expected[2];
    assert!(
        along([origin.x, origin.y, origin.z]).abs() <= TOLERANCE,
        "{origin:?}"
    );
    assert!(
        (along([normal.x, normal.y, normal.z]).abs() - 1.0).abs() <= TOLERANCE,
        "{normal:?}"
    );
    let [input] = mirror.plane.inputs.as_slice() else {
        panic!("one plane input: {:#?}", mirror.plane.inputs);
    };
    let Some(InputReference::Picks(datum)) = &input.reference else {
        panic!("a picked plane: {input:#?}");
    };
    let feature = design::feature(ir, 1).id.clone();
    assert_eq!(
        targets(&datum.picks),
        [&PickTarget::Datum {
            feature,
            part: None
        }]
    );
    let copy = design::feature(ir, 9).id.as_str();
    assert_eq!(
        charged(result, CreoLossCode::FeatureMirrorCopyAssumed),
        [Some(copy)]
    );
    assert!(charged(result, CreoLossCode::FeatureMirrorCopyUnread).is_empty());
    assert!(charged(result, CreoLossCode::FeatureMirrorPlaneReferenceUnread).is_empty());
    assert_valid(result);
}

#[test]
fn a_mirrored_copy_states_its_source_and_its_plane() {
    assert_mirror(&part(STATUS), [0.0, 1.0, 0.0]);
}

/// The copy swaps x and y, and datum plane 4 is the plane `x = y`.
#[test]
fn a_copy_mirrored_about_a_tilted_datum_plane_names_it() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let datums = datum_plane_payload(
        [-1.0, -1.0, 1.0, 1.0, -half, -half, -1.0, half, half, 1.0],
        [
            half, 0.0, half, half, 0.0, -half, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
        ],
    );
    let swap = b"\x18\x0f\x18\x0f\x18\x18\x18\x18\x0f\x18\xe5";
    assert_mirror(&copied(STATUS, datums, swap), [half, -half, 0.0]);
}

#[test]
fn a_copy_listed_before_its_source_keeps_its_own_operation() {
    let result = part(b"Datum Plane id 1\0Protrusion id 9\0Protrusion id 7\0");
    let copy = design::feature(result.ir(), 9);
    assert!(
        !matches!(copy.definition.operation, FeatureOperation::Pattern(_)),
        "{copy:#?}"
    );
    assert_eq!(
        charged(&result, CreoLossCode::FeatureMirrorCopyUnread),
        [Some(copy.id.as_str())]
    );
    assert_valid(&result);
}
