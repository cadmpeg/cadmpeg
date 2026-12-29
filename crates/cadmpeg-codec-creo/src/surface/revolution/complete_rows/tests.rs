// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::test_support::revolved_rows::{body, cone_envelope, scalars, torus_envelope, FRAME};

#[test]
fn complete_cone_reads_placement_and_signed_angle() {
    for negative in [false, true] {
        let angle = if negative { -0.5 } else { 0.5 };
        let bytes = body(cone_envelope(negative), FRAME, &[angle]);
        let layout = inline_body(SurfaceKind::Cone, &bytes).expect("complete cone");
        let Some(InlineSurfaceCarrier::Cone(frame)) = layout.carrier else {
            panic!("cone");
        };
        assert_eq!(frame.frame().origin(), [4.0, -2.0, 3.0]);
        assert_eq!(frame.frame().axis(), [0.0, 1.0, 0.0]);
        assert_eq!(
            frame.frame().ref_direction(),
            [0.0, 0.0, if negative { -1.0 } else { 1.0 }]
        );
        assert_eq!(frame.half_angle().get().get(), 0.5);
        assert_eq!(layout.terminal_close, bytes.len().checked_sub(1));
    }
}

#[test]
fn complete_torus_and_sphere_read_their_own_radii() {
    for major in [0.0, 2.0] {
        let bytes = body(torus_envelope(major), FRAME, &[major, 0.5]);
        let layout = inline_body(SurfaceKind::TorusOrSphere, &bytes).expect("complete type 26");
        let Some(InlineSurfaceCarrier::Torus(frame)) = layout.carrier else {
            panic!("type 26");
        };
        assert_eq!(frame.frame().origin(), [4.0, -2.0, 3.0]);
        assert_eq!(frame.frame().axis(), [0.0, 1.0, 0.0]);
        assert_eq!(frame.frame().ref_direction(), [0.0, 0.0, 1.0]);
        assert_eq!(frame.major_radius().get(), major);
        assert_eq!(frame.minor_radius().get(), 0.5);
    }
}

#[test]
fn complete_rows_refuse_invalid_domains_and_extents() {
    let valid = torus_envelope(2.0);
    for (slot, value) in [
        (2, 0.0),
        (2, -1.0),
        (2, TAU + 0.01),
        (3, -PI),
        (3, -PI - 1.0),
        (3, PI + 0.01),
        (4, -1.0),
        (4, f64::NAN),
        (1, f64::INFINITY),
    ] {
        let mut envelope = valid;
        *envelope.get_mut(slot).expect("slot") = value;
        assert!(
            inline_body(
                SurfaceKind::TorusOrSphere,
                &body(envelope, FRAME, &[2.0, 0.5])
            )
            .is_none(),
            "slot {slot}"
        );
    }
    let mut two_short = valid;
    *two_short.get_mut(4).expect("x low") += 0.1;
    *two_short.get_mut(5).expect("y low") += 0.1;
    assert!(inline_body(
        SurfaceKind::TorusOrSphere,
        &body(two_short, FRAME, &[2.0, 0.5])
    )
    .is_none());
}

#[test]
fn a_cone_keeps_its_carrier_when_only_radial_extents_are_shortened() {
    let shortened = |slots: &[(usize, f64)]| {
        let mut envelope = cone_envelope(false);
        for (slot, change) in slots {
            *envelope.get_mut(*slot).expect("slot") += change;
        }
        complete_row(SurfaceKind::Cone, &body(envelope, FRAME, &[0.5]))
            .map(|row| row.assumed_extent)
    };
    assert_eq!(shortened(&[]), Some(false));
    assert_eq!(shortened(&[(4, 0.1), (9, -0.1)]), Some(true));
    assert_eq!(shortened(&[(4, 0.1), (5, 0.1)]), None);
    assert_eq!(shortened(&[(4, 0.1), (9, 0.1)]), None);
}

#[test]
fn complete_rows_refuse_invalid_frames_and_suffixes() {
    for (slot, value) in [(0, 0.1), (1, -1.0), (1, 2.0), (9, f64::INFINITY)] {
        let mut frame = FRAME;
        *frame.get_mut(slot).expect("slot") = value;
        assert!(inline_body(
            SurfaceKind::TorusOrSphere,
            &body(torus_envelope(2.0), frame, &[2.0, 0.5])
        )
        .is_none());
    }
    for suffix in [[-1.0, 0.5], [2.0, 0.0], [2.0, -0.5], [2.0, f64::NAN]] {
        assert!(inline_body(
            SurfaceKind::TorusOrSphere,
            &body(torus_envelope(2.0), FRAME, &suffix)
        )
        .is_none());
    }
    for angle in [0.0, FRAC_PI_2, -FRAC_PI_2, f64::INFINITY] {
        assert!(inline_body(
            SurfaceKind::Cone,
            &body(cone_envelope(false), FRAME, &[angle])
        )
        .is_none());
    }
}

#[test]
fn complete_rows_require_all_slots_and_both_closes() {
    let bytes = body(torus_envelope(2.0), FRAME, &[2.0, 0.5]);
    for end in 0..bytes.len() {
        assert!(inline_body(
            SurfaceKind::TorusOrSphere,
            bytes.get(..end).expect("prefix")
        )
        .is_none());
    }
    let mut bad_ref = scalars(torus_envelope(2.0));
    bad_ref.extend_from_slice(&[0xf7, 0x80, 1, 0xe3]);
    bad_ref.extend(scalars(FRAME));
    bad_ref.extend(scalars([2.0, 0.5]));
    bad_ref.push(0xe3);
    assert!(inline_body(SurfaceKind::TorusOrSphere, &bad_ref).is_none());
    let mut bad_close = bytes;
    *bad_close.last_mut().expect("close") = 0xe1;
    assert!(inline_body(SurfaceKind::TorusOrSphere, &bad_close).is_none());
    assert!(inline_body(
        SurfaceKind::Cylinder,
        &body(torus_envelope(2.0), FRAME, &[2.0, 0.5])
    )
    .is_none());
}

#[test]
fn scalar_runs_bound_repeats_and_replacements() {
    for (bytes, expected) in [
        (vec![0x0b], 0.06),
        (vec![0x0c], 0.1),
        (vec![0x0d], 0.25),
        (vec![0x0e], 0.5),
        (vec![0x12], FRAC_PI_2),
        (vec![0x17], -TAU),
        (vec![0x00, 0x0f, 1], f64::from_bits(1.0_f64.to_bits() + 1)),
        (
            vec![0x01, 0x12, 0x2d, 0x18],
            f64::from_bits((FRAC_PI_2.to_bits() & !0xffff) | 0x2d18),
        ),
        (vec![0xa4, 0, 0, 0, 0, 0, 0], -0.125),
        (vec![0x2f, 0x10, 0], 4.0),
    ] {
        assert_eq!(run::<1>(&bytes, 0), Some(([expected], bytes.len())));
    }
    assert_eq!(run::<4>(&[0x0f, 0xe6], 0), Some(([1.0; 4], 2)));
    assert_eq!(run::<1>(&[0xe4], 0), None);
    assert_eq!(run::<2>(&[0x0f, 0xe6], 0), None);
    assert_eq!(run::<1>(&[0x00, 0x18, 1], 0), None);
    assert_eq!(run::<1>(&[0x00, 0x0f], 0), None);
    assert!(read_suffix(&[0x0f, 0xe4], 0, SurfaceKind::TorusOrSphere).is_none());
}

#[test]
fn named_local_system_ends_before_the_next_positional_row() {
    let mut bytes = LOCAL_SYSTEM_PREFIX.to_vec();
    bytes.extend(scalars(FRAME));
    let expected = bytes.len();
    bytes.extend_from_slice(&[0xf1, 0xf7, 28, 0xe3]);
    bytes.extend_from_slice(&[7, 0x26, 4, 1, 0, 0]);
    bytes.extend(body(torus_envelope(2.0), FRAME, &[2.0, 0.5]));
    assert_eq!(closed_local_system_len(&bytes), Some(expected));
    assert_eq!(
        closed_local_system_len(bytes.get(..expected).expect("frame")),
        None
    );
}

#[test]
fn wholly_named_type26_requires_one_complete_frame_and_each_suffix_field() {
    use crate::surface::{SurfaceNamedParameter, SurfaceNamedValue, SurfacePrototypeFamily};
    let field = |name: &str, body: Vec<u8>| SurfaceNamedParameter {
        name: name.to_owned(),
        value: SurfaceNamedValue::Opaque(body.clone()),
        body,
        offset: 0,
        value_offset: 0,
    };
    let mut matrix = LOCAL_SYSTEM_PREFIX.to_vec();
    matrix.extend(scalars(FRAME));
    let prototype = SurfacePrototypeRecord {
        family: SurfacePrototypeFamily::Torus(crate::surface::TorusLabel::Torus),
        offset: 0,
        parameters: vec![
            field("local_sys", matrix),
            field("radius1", scalars([2.0])),
            field("radius2", scalars([0.5])),
        ],
    };
    let frame = named_torus(None, &prototype).expect("wholly named torus");
    assert_eq!(frame.major_radius().get(), 2.0);
    assert_eq!(frame.minor_radius().get(), 0.5);
    assert_eq!(frame.frame().origin(), [4.0, -2.0, 3.0]);
    for (trailer, admitted) in [
        (vec![0xe1], true),
        (vec![0xe3], false),
        (vec![0xe1, 0xe1], false),
    ] {
        let mut closed = prototype.clone();
        closed
            .parameters
            .first_mut()
            .expect("local system")
            .body
            .extend(trailer);
        assert_eq!(named_torus(None, &closed).is_some(), admitted);
    }
    for trailer in [vec![0xe3], vec![0xf1, 0xf7], vec![0xf1, 0xf7, 28, 0x18]] {
        let mut malformed = prototype.clone();
        malformed
            .parameters
            .last_mut()
            .expect("radius2")
            .body
            .extend(trailer);
        assert!(named_torus(None, &malformed).is_none());
    }
    let mut with_trailer = prototype.clone();
    with_trailer
        .parameters
        .last_mut()
        .expect("radius2")
        .body
        .extend_from_slice(&[0xf1, 0xf7, 28]);
    assert!(named_torus(None, &with_trailer).is_some());
    let mut missing = prototype.clone();
    missing.parameters.pop();
    assert!(named_torus(None, &missing).is_none());
    let mut duplicate = prototype;
    duplicate.parameters.push(field("radius1", scalars([2.0])));
    assert!(named_torus(None, &duplicate).is_none());
}

#[test]
fn an_envelope_ends_at_the_prototype_of_its_own_family() {
    let label = |family: &str| format!("\0srf_prim_ptr({family})\0").into_bytes();
    let row = |values: &[f64], family: &str| {
        let mut bytes = scalars(values.iter().copied());
        let end = bytes.len();
        bytes.push(0xe0);
        bytes.extend(label(family));
        (bytes, end)
    };
    let cone = cone_envelope(false);
    let torus = torus_envelope(2.0);
    for (kind, values, family) in [
        (SurfaceKind::Cone, cone, "cone"),
        (SurfaceKind::TorusOrSphere, torus, "torus"),
        (SurfaceKind::TorusOrSphere, torus, "sphere"),
    ] {
        let (bytes, end) = row(&values, family);
        assert_eq!(envelope_len_before_prototype(kind, &bytes), Some(end));
    }
    for (kind, values, family) in [
        (SurfaceKind::Cone, cone.as_slice(), "torus"),
        (SurfaceKind::TorusOrSphere, torus.as_slice(), "cone"),
        (SurfaceKind::Cylinder, cone.as_slice(), "cylinder"),
        (
            SurfaceKind::Cone,
            cone.get(..9).expect("nine slots"),
            "cone",
        ),
    ] {
        let (bytes, _) = row(values, family);
        assert_eq!(envelope_len_before_prototype(kind, &bytes), None);
    }
}
