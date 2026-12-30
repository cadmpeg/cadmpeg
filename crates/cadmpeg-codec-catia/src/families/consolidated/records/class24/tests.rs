// SPDX-License-Identifier: Apache-2.0
//! Complete selector forms and contradictory parameter relations.

use super::{parse, Class24Accuracy, Class24SourceRelation};

fn payload(selector: u16, lead: u8, values: &[f64]) -> Vec<u8> {
    let mut bytes = vec![0x82, 0x05, 0x09, lead];
    bytes.extend_from_slice(&selector.to_le_bytes());
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn class24_negative_scale_reverses_endpoint_pairing() {
    let values = [0.0, 10.0, -0.25, 0.0, 5.0, -2.0, 10.0, 0.25];
    let relation = parse(&payload(0x0d87, 0x0a, &values)).expect("negative scale map");
    assert!(
        matches!(relation.source, Class24SourceRelation::Affine { scale, .. } if scale.get() == -2.0)
    );
    for (index, replacement) in [
        (0, 10.0),
        (3, 5.0),
        (5, 0.0),
        (5, 2.0),
        (6, 0.0),
        (5, f64::NAN),
        (6, f64::INFINITY),
        (5, f64::MAX),
    ] {
        let mut invalid = values;
        invalid[index] = replacement;
        assert!(
            parse(&payload(0x0d87, 0x0a, &invalid)).is_none(),
            "lane {index}"
        );
    }
}

#[test]
fn class24_accuracy_closure_preserves_sign_and_exact_zero_words() {
    let repeated = [0.0, 10.0, -0.0, 0.0];
    assert!(
        matches!(parse(&payload(0x0587, 0x0a, &repeated)).expect("negative zero accuracy").accuracy,
        Class24Accuracy::Repeated { signed } if signed.get().is_sign_negative())
    );
    let mut wrong = repeated;
    wrong[3] = -0.0;
    assert!(parse(&payload(0x0587, 0x0a, &wrong)).is_none());
    assert!(parse(&payload(0x0587, 0x0b, &[0.0, 10.0, 1.0])).is_none());
    assert!(parse(&payload(0x0587, 0x0a, &[0.0, 10.0, -0.25, -0.25])).is_none());
}

#[test]
fn class24_sites_and_identity_use_derived_arithmetic_tolerance() {
    let adjacent_upper = f64::from_bits(10.0_f64.to_bits() + 1);
    assert!(parse(&payload(
        0x0585,
        0x0a,
        &[0.0, 10.0, 0.0, adjacent_upper, 0.0]
    ))
    .is_some());
    assert!(parse(&payload(0x0585, 0x0a, &[0.0, 10.0, 0.0, 11.0, 0.0])).is_none());
    assert!(parse(&payload(0x0584, 0x0a, &[0.0, 10.0, 0.0, 9.0, 1.0, 0.0])).is_none());
    assert!(parse(&payload(
        0x0987,
        0x0b,
        &[-1.0e7, 1.0e7, 0.0, -1.0e7 + 1.5e-7, 1.0e7]
    ))
    .is_some());
    assert!(parse(&payload(0x0987, 0x0b, &[0.0, 10.0, 0.0, 1.0, 10.0])).is_none());
}
