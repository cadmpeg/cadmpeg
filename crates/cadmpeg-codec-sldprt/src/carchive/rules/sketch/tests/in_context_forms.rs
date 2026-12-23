//! The in-context forms of a face, its body and a cylinder in a reference.

use super::with_reader;
use crate::carchive::rules::sketch::{
    in_context_body_ffs_lead, in_context_cylinder_at, in_context_face_body_at,
};
use crate::test_support::carchive::{inline_declaration, put_f64s, put_u32};

/// A compressed body of `payload` bytes: u8 `0`, u32 `A`, u8 `0`, u32 `B` = `A` − 5 and `B` bytes.
fn compressed_body(payload: usize) -> Vec<u8> {
    let mut bytes = vec![0];
    put_u32(&mut bytes, u32::try_from(payload + 5).expect("a"));
    bytes.push(0);
    put_u32(&mut bytes, u32::try_from(payload).expect("b"));
    bytes.resize(bytes.len() + payload, 0x11);
    bytes
}

/// A face's box `values`, u32 `1`, a compressed body, u16 `0`, two u32, u16 `0` and a declaration.
fn face_box(values: [f64; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &values);
    put_u32(&mut bytes, 1);
    bytes.extend(compressed_body(40));
    bytes.extend([0, 0]);
    put_u32(&mut bytes, 0x26ee);
    put_u32(&mut bytes, 0x86);
    bytes.extend([0, 0]);
    bytes.extend(inline_declaration("moSolidRef_w"));
    bytes
}

#[test]
fn an_in_context_face_box_can_precede_a_declared_solid_reference() {
    let bytes = face_box([-1.0, 1.0, 1.0, -1.0]);
    with_reader(&bytes, |r| {
        assert!(in_context_face_body_at(r, 0, 1));
        assert!(in_context_face_body_at(r, 0, 4));
    });
}

#[test]
fn a_searched_in_context_face_box_holds_four_unit_values() {
    let bytes = face_box([-1.0, 0.5, 1.0, -1.0]);
    with_reader(&bytes, |r| {
        assert!(in_context_face_body_at(r, 0, 1));
        assert!(!in_context_face_body_at(r, 0, 4));
    });
}

#[test]
fn an_in_context_body_lead_can_hold_an_i32_minus_one() {
    let mut bytes = vec![0; 12];
    bytes.extend([0xff; 4]);
    bytes.extend([0; 4]);
    with_reader(&bytes, |r| {
        assert!(in_context_body_ffs_lead(r, 20));
        assert!(!in_context_body_ffs_lead(r, 16));
    });
    bytes[18] = 1;
    with_reader(&bytes, |r| assert!(!in_context_body_ffs_lead(r, 20)));
}

/// An in-context cylinder after its context component: twelve zero bytes, i32 `-1`, eleven f64,
/// seven zero bytes and `end`.
fn cylinder(end: [u8; 2]) -> Vec<u8> {
    let mut bytes = vec![0; 12];
    bytes.extend([0xff; 4]);
    put_f64s(
        &mut bytes,
        &[
            -0.0136, -0.0005, 1.0, -1.0, -0.273, 0.0123, 0.391, 0.155, 0.988, 0.0, 0.005,
        ],
    );
    bytes.extend([0; 7]);
    bytes.extend(end);
    bytes
}

#[test]
fn an_in_context_cylinder_ends_after_its_u16_three() {
    let bytes = cylinder([3, 0]);
    with_reader(&bytes, |r| {
        assert_eq!(in_context_cylinder_at(r, 0), Some((16, bytes.len())));
    });
    let bytes = cylinder([4, 0]);
    with_reader(&bytes, |r| assert_eq!(in_context_cylinder_at(r, 0), None));
}

/// A context component's version, twelve zero bytes, i32 `-1`, ten zero bytes and a name.
fn versioned_name(version: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = version.to_le_bytes().to_vec();
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes.extend(vec![0; zeros]);
    bytes.extend([0xff, 0xfe, 0xff, 1, b'P', 0]);
    bytes
}

#[test]
fn a_name_follows_the_version_after_a_context_component() {
    let name = |bytes: Vec<u8>| {
        let mut found = None;
        with_reader(&bytes, |reader| {
            found = super::super::versioned_name_at(reader, 0);
        });
        found
    };
    assert_eq!(name(versioned_name(6000, 10)), Some(30));
    // No version, and a name that does not follow at once.
    assert_eq!(name(versioned_name(1, 10)), None);
    assert_eq!(name(versioned_name(6000, 12)), None);
}
