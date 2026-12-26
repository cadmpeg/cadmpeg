// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::test_fixtures::{content_at, parse as with_view};
use cadmpeg_core::serde_erase::json;

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn real(bytes: &mut Vec<u8>, value: f64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn empty_list(bytes: &mut Vec<u8>) {
    word(bytes, LIST_MARKER);
    word(bytes, 0);
}

fn point_list(bytes: &mut Vec<u8>, references: &[u32]) {
    let count = u32::try_from(references.len()).expect("fixture count");
    word(bytes, LIST_MARKER);
    word(bytes, count);
    word(bytes, count);
    word(bytes, 0);
    for reference in references {
        word(bytes, 0x8000_0000 | reference);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Auxiliary {
    List,
    None,
    TwoLists,
}

pub(crate) fn prefix_at(first: u32, second: u32, auxiliary: Auxiliary, version: u8) -> Vec<u8> {
    let stamps: &[i32] = if version >= 23 { &[-1] } else { &[] };
    let mut bytes = content_at(8, version, stamps);
    word(&mut bytes, 0x4_0000);
    word(&mut bytes, 3);
    point_list(&mut bytes, &[first, second]);
    match auxiliary {
        Auxiliary::List => empty_list(&mut bytes),
        Auxiliary::None => {
            word(&mut bytes, 0);
            word(&mut bytes, 0);
        }
        Auxiliary::TwoLists => {
            word(&mut bytes, 1);
            word(&mut bytes, 0);
            empty_list(&mut bytes);
            point_list(&mut bytes, &[first, second]);
        }
    }
    bytes
}

pub(crate) fn prefix(first: u32, second: u32, auxiliary: Auxiliary) -> Vec<u8> {
    prefix_at(first, second, auxiliary, 23)
}

pub(crate) fn reference_fixture(first: u32, second: u32, auxiliary: Auxiliary) -> Vec<u8> {
    reference_fixture_at(first, second, auxiliary, 23)
}

pub(crate) fn reference_fixture_at(
    first: u32,
    second: u32,
    auxiliary: Auxiliary,
    version: u8,
) -> Vec<u8> {
    let mut bytes = prefix_at(first, second, auxiliary, version);
    for value in [5, 0, 77] {
        word(&mut bytes, value);
    }
    bytes
}

struct Unfixed {
    state: u32,
    form: u32,
    pole_value: u32,
    curve_values: [u32; 2],
    knots: [f64; 6],
}

const USUAL: Unfixed = Unfixed {
    state: 0,
    form: 0,
    pole_value: 8,
    curve_values: [1, 1],
    knots: [0., 0., 0., 1., 1., 1.],
};

pub(crate) fn curve_fixture(first: u32, second: u32, weights: &[f64]) -> Vec<u8> {
    curve_fixture_with(first, second, weights, &USUAL)
}

pub(crate) fn clamped_polynomial_fixture(
    first: u32,
    second: u32,
    poles: &[[f64; 2]],
    knots: &[f64],
    degree: u32,
    state: u32,
) -> Vec<u8> {
    let mut bytes = prefix_at(first, second, Auxiliary::List, 22);
    for value in [4, state, 1, degree] {
        word(&mut bytes, value);
    }
    real(&mut bytes, 1e-9);
    let knot_count = u32::try_from(knots.len()).expect("knot count");
    for value in [knot_count, knot_count, 8] {
        word(&mut bytes, value);
    }
    for value in knots {
        real(&mut bytes, *value);
    }
    for value in [0, 0, 8] {
        word(&mut bytes, value);
    }
    let pole_count = u32::try_from(poles.len()).expect("pole count");
    for value in [pole_count, pole_count, 8] {
        word(&mut bytes, value);
    }
    for pole in poles {
        for value in pole {
            real(&mut bytes, *value);
        }
    }
    real(&mut bytes, 1e-12);
    for value in [1, 1] {
        word(&mut bytes, value);
    }
    let d = usize::try_from(degree).expect("degree");
    for value in [knots[d], knots[poles.len()], 0.0] {
        real(&mut bytes, value);
    }
    word(&mut bytes, 8);
    bytes
}

fn curve_fixture_with(first: u32, second: u32, weights: &[f64], unfixed: &Unfixed) -> Vec<u8> {
    let mut bytes = prefix(first, second, Auxiliary::List);
    for value in [4, unfixed.state, unfixed.form, 2] {
        word(&mut bytes, value);
    }
    real(&mut bytes, 1e-9);
    for value in [6, 6, 8] {
        word(&mut bytes, value);
    }
    for value in unfixed.knots {
        real(&mut bytes, value);
    }
    let weight_count = u32::try_from(weights.len()).expect("fixture count");
    for value in [weight_count, weight_count, 8] {
        word(&mut bytes, value);
    }
    for value in weights {
        real(&mut bytes, *value);
    }
    for value in [3, unfixed.pole_value, 8] {
        word(&mut bytes, value);
    }
    for pole in [[0., 0.], [1., 1.], [2., 0.]] {
        for value in pole {
            real(&mut bytes, value);
        }
    }
    real(&mut bytes, 1e-12);
    for value in unfixed.curve_values {
        word(&mut bytes, value);
    }
    for value in [0., 1., 0.] {
        real(&mut bytes, value);
    }
    word(&mut bytes, 8);
    bytes
}

pub(crate) fn record_at(bytes: &[u8], version: u8) -> Result<PmDcSketchEntityPayload, CodecError> {
    with_view(bytes, |ctx, source| parse(ctx, source, version))
}

pub(crate) fn record(bytes: &[u8]) -> Result<PmDcSketchEntityPayload, CodecError> {
    record_at(bytes, 23)
}

fn data(bytes: &[u8]) -> MemberCurveRecord {
    let PmDcSketchEntityKind::MemberCurve { data } = record(bytes).expect("member curve").kind
    else {
        panic!("member curve");
    };
    *data
}

#[test]
fn every_truncated_prefix_and_trailing_byte_is_refused() {
    for mut bytes in [
        curve_fixture(4, 5, &[1., 2., 1.]),
        reference_fixture(4, 5, Auxiliary::TwoLists),
    ] {
        for end in 0..bytes.len() {
            assert!(record(&bytes[..end]).is_err(), "prefix {end}");
        }
        bytes.push(0);
        assert!(record(&bytes).is_err());
    }
}

#[test]
fn an_unrecognised_shape_is_skipped_not_admitted() {
    let good = curve_fixture(4, 5, &[1., 2., 1.]);
    let find = |header: [u32; 3]| {
        let header: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
        good.windows(header.len())
            .position(|window| window == header.as_slice())
            .expect("lane header")
    };
    let at = find([3, 3, 8]);
    let mut width = good.clone();
    width[at + 8..at + 12].copy_from_slice(&4u32.to_le_bytes());
    assert!(matches!(record(&width), Err(CodecError::NotImplemented(_))));
    let at = find([4, 0, 0]);
    let mut kind = good;
    kind[at..at + 4].copy_from_slice(&6u32.to_le_bytes());
    assert!(matches!(record(&kind), Err(CodecError::NotImplemented(_))));
    let mut gate = reference_fixture(4, 5, Auxiliary::None);
    let at = gate.len() - 20;
    gate[at..at + 4].copy_from_slice(&2u32.to_le_bytes());
    assert!(matches!(record(&gate), Err(CodecError::NotImplemented(_))));
}

#[test]
fn unequal_weight_and_pole_counts_keep_both_lanes_native() {
    for weights in [&[0.5][..], &[0.5, 1.5, 2.5, 3.5][..]] {
        let bytes = curve_fixture(4, 5, weights);
        let data = data(&bytes);
        let MemberCurveBody::Curve(curve) = &data.body else {
            panic!("curve body");
        };
        assert_eq!(
            curve.weights.iter().map(|v| v.get()).collect::<Vec<_>>(),
            weights
        );
        assert_eq!(curve.poles.len(), 3);
        assert_eq!(
            curve.interval.map(cadmpeg_ir::scalar::FiniteReal::get),
            [0.0, 1.0]
        );
        assert_eq!(
            data.native_loss_code(),
            crate::loss::InventorLossCode::SketchMemberCurveWeightsNative
        );
        assert!(data.native_reason().contains("weight association"));
        let wire = json::to_value(&data).expect("serialize member curve");
        assert_eq!(
            json::from_value::<MemberCurveRecord>(wire).expect("deserialize"),
            data
        );
        for end in 0..bytes.len() {
            assert!(record(&bytes[..end]).is_err(), "prefix {end}");
        }
    }
}

#[test]
fn segment_major_16_reference_form_parses_and_rejects_invalid_shapes() {
    let build = |points: &[u32], state: u32, tag: u8, value: u32| {
        let mut bytes = content_at(8, 16, &[]);
        word(&mut bytes, 0x40);
        word(&mut bytes, 0x8000_0021);
        point_list(&mut bytes, points);
        word(&mut bytes, state);
        bytes.push(tag);
        word(&mut bytes, value);
        bytes
    };
    for (points, value) in [(&[4, 5][..], 3738_u32), (&[4, 5, 6][..], 3623_u32)] {
        let mut bytes = build(points, 1, 0, value);
        let parsed = record_at(&bytes, 16).expect("v16 member curve");
        assert_eq!(parsed.save_version_major, 16);
        let PmDcSketchEntityKind::MemberCurve { data } = parsed.kind else {
            panic!("member curve");
        };
        assert_eq!(data.points.references().len(), points.len());
        assert!(data.auxiliary.is_empty());
        assert_eq!(data.state, 1);
        assert_eq!(data.body, MemberCurveBody::Reference { value });
        assert_eq!(
            data.native_loss_code(),
            crate::loss::InventorLossCode::SketchMemberCurveNative
        );
        for end in 0..bytes.len() {
            assert!(record_at(&bytes[..end], 16).is_err(), "prefix {end}");
        }
        bytes.push(0);
        assert!(matches!(
            record_at(&bytes, 16),
            Err(CodecError::NotImplemented(_))
        ));
    }
    assert!(matches!(
        record_at(&build(&[4, 5], 2, 0, 100), 16),
        Err(CodecError::NotImplemented(_))
    ));
    assert!(matches!(
        record_at(&build(&[4, 5], 1, 1, 100), 16),
        Err(CodecError::NotImplemented(_))
    ));
    assert!(matches!(
        record_at(&build(&[4, 5], 1, 0, 100), 17),
        Err(CodecError::NotImplemented(_))
    ));
}
