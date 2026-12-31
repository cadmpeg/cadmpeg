//! The two geometry-point layouts share one tail.

use super::super::{
    compact_geometry_locus_point_coordinates, compact_legacy_embedded_geometry_coordinates,
};
use crate::resolved_features::endpoints::extended_identity_inline_line_record;
use crate::resolved_features::{
    LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER,
};
use cadmpeg_ir::scalar::FiniteVector;

fn write_tail(payload: &mut [u8], tag: usize, point: [f64; 2], state: u32, between: [u8; 6]) {
    payload[tag..tag + 2].copy_from_slice(&[0x1e, 0x00]);
    payload[tag + 2..tag + 10].copy_from_slice(&point[0].to_le_bytes());
    payload[tag + 10..tag + 18].copy_from_slice(&point[1].to_le_bytes());
    payload[tag + 18..tag + 22].copy_from_slice(&state.to_le_bytes());
    payload[tag + 22..tag + 28].copy_from_slice(&between);
    payload[tag + 28..tag + 32].copy_from_slice(&(-2i32).to_le_bytes());
    payload[tag + 74..tag + 78].copy_from_slice(&1u32.to_le_bytes());
    let next = tag + 78;
    payload[next..next + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
}

fn legacy_point(point: [f64; 2], between: [u8; 6]) -> Vec<u8> {
    let mut payload = vec![0u8; 42 + 78 + SKETCH_MARKER.len()];
    payload[..LEGACY_SKETCH_MARKER.len()].copy_from_slice(LEGACY_SKETCH_MARKER);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[19..23].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[23..25].copy_from_slice(&1u16.to_le_bytes());
    payload[31..42].copy_from_slice(&[0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    write_tail(&mut payload, 42, point, 7, between);
    payload
}

fn current_point(prefix: &[u8], point: [f64; 2], between: [u8; 6]) -> Vec<u8> {
    let mut payload = vec![0u8; 56 + 78 + SKETCH_MARKER.len()];
    payload[..prefix.len()].copy_from_slice(prefix);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&1u32.to_le_bytes());
    payload[23..27].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[27..29].copy_from_slice(&1u16.to_le_bytes());
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0f64.to_le_bytes());
    write_tail(&mut payload, 56, point, 0x0001_0000, between);
    payload
}

#[test]
fn both_geometry_point_layouts_read_one_tail() {
    let point = [1.5, -2.25];
    let legacy = legacy_point(point, [0; 6]);
    let current = current_point(SKETCH_MARKER, point, [0, 0, 0, 0, 1, 0]);
    assert_eq!(
        compact_legacy_embedded_geometry_coordinates(&legacy, 0).map(FiniteVector::get),
        Some(point)
    );
    assert_eq!(
        compact_geometry_locus_point_coordinates(&current, 0).map(FiniteVector::get),
        Some(point)
    );
    assert!(compact_legacy_embedded_geometry_coordinates(
        &legacy_point(point, [0, 0, 0, 0, 1, 0]),
        0
    )
    .is_none());
    assert!(compact_geometry_locus_point_coordinates(
        &current_point(SKETCH_MARKER, point, [0; 6]),
        0
    )
    .is_none());

    let mut broken = current.clone();
    broken[56 + 28] ^= 1;
    assert!(compact_geometry_locus_point_coordinates(&broken, 0).is_none());
    let mut unreadable = current.clone();
    unreadable[56 + 2..56 + 10].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(compact_geometry_locus_point_coordinates(&unreadable, 0).is_none());

    let extended = current_point(LEGACY_EXTENDED_SKETCH_MARKER, point, [0, 0, 0, 0, 1, 0]);
    assert!(extended_identity_inline_line_record(&extended, 0));
    assert!(compact_geometry_locus_point_coordinates(&extended, 0).is_none());
    let mut extended_nan = extended.clone();
    extended_nan[56 + 2..56 + 10].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(extended_identity_inline_line_record(&extended_nan, 0));
    assert_eq!(
        super::super::marker_coordinates(&current, 0).map(FiniteVector::get),
        Some(point)
    );
}

#[test]
fn packed_legacy_inline_arc_admits_its_center() {
    for tag in [0x12_u8, 0x16_u8] {
        let mut payload = vec![0_u8; 131];
        payload[0..5].copy_from_slice(LEGACY_SKETCH_MARKER);
        payload[5..13].copy_from_slice(&[0xff; 8]);
        payload[13..17].copy_from_slice(&2_u32.to_le_bytes()); // native code 2
        payload[17..19].copy_from_slice(&[0; 2]);
        payload[19..23].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]); // Locus::Profile
        payload[23..25].copy_from_slice(&1_u16.to_le_bytes()); // role 1
        payload[29..33].copy_from_slice(&[0x04, 0x00, 0x00, 0x00]);
        payload[40..48].copy_from_slice(&1.0_f64.to_le_bytes());
        payload[48..50].copy_from_slice(&[tag, 0x00]);
        payload[50..58].copy_from_slice(&0.0_f64.to_le_bytes()); // center u
        payload[58..66].copy_from_slice(&0.0_f64.to_le_bytes()); // center v
        payload[66..68].copy_from_slice(&11_u16.to_le_bytes());
        payload[76..80].copy_from_slice(&1_u32.to_le_bytes());
        payload[80..88].copy_from_slice(&1.0_f64.to_le_bytes()); // start u
        payload[88..96].copy_from_slice(&0.0_f64.to_le_bytes()); // start v
        payload[96..104].copy_from_slice(&0.0_f64.to_le_bytes()); // end u
        payload[104..112].copy_from_slice(&1.0_f64.to_le_bytes()); // end v
        payload[122..126].copy_from_slice(&2_u32.to_le_bytes());
        payload[126..131].copy_from_slice(SKETCH_MARKER);

        assert_eq!(
            super::super::marker_coordinates(&payload, 0).map(FiniteVector::get),
            Some([0.0, 0.0]),
            "tag 0x{tag:02x}"
        );
    }
}

#[test]
fn marker_local_id_skips_zero_padded_legacy_extended_profile_point() {
    let mut payload = vec![0_u8; 151];
    payload[0..5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&0_u32.to_le_bytes()); // native code 0
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]); // Locus::Profile
    payload[27..29].copy_from_slice(&1_u16.to_le_bytes()); // role 1
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[56..58].copy_from_slice(&[0x1e, 0x00]);
    payload[58..66].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[66..74].copy_from_slice(&2.0_f64.to_le_bytes());
    payload[74..78].copy_from_slice(&[0x00, 0x00, 0x02, 0x00]); // standard link_count = 2
    payload[78..86].copy_from_slice(&[0x10, 0x00, 0x01, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[86..94].copy_from_slice(&[0x10, 0x00, 0x02, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[94..100].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
    // 136..142 is zero padding; +142 is the next marker's object index.
    payload[142..146].copy_from_slice(&7_u32.to_le_bytes());
    payload[146..151].copy_from_slice(SKETCH_MARKER);

    assert!(super::super::marker_coordinates(&payload, 0).is_some());
    assert_eq!(super::super::marker_local_id(&payload, 0), None);
}

#[test]
fn marker_local_id_reads_nonzero_trailer_on_legacy_extended_profile_point() {
    let mut payload = vec![0_u8; 151];
    payload[0..5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&0_u32.to_le_bytes()); // native code 0
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]); // Locus::Profile
    payload[27..29].copy_from_slice(&1_u16.to_le_bytes()); // role 1
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[56..58].copy_from_slice(&[0x1e, 0x00]);
    payload[58..66].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[66..74].copy_from_slice(&2.0_f64.to_le_bytes());
    payload[74..78].copy_from_slice(&[0x00, 0x00, 0x02, 0x00]); // standard link_count = 2
    payload[78..86].copy_from_slice(&[0x10, 0x00, 0x01, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[86..94].copy_from_slice(&[0x10, 0x00, 0x02, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[94..100].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
    // paired_identities trailer: nonzero identifier 7 at +138, next marker's object index 9 at +142.
    payload[138..142].copy_from_slice(&7_u32.to_le_bytes());
    payload[142..146].copy_from_slice(&9_u32.to_le_bytes());
    payload[146..151].copy_from_slice(SKETCH_MARKER);

    assert!(super::super::marker_coordinates(&payload, 0).is_some());
    assert_eq!(super::super::marker_local_id(&payload, 0), Some(7));
}

#[test]
fn marker_local_id_offset_uses_146_for_additional_linked_profile_point() {
    let mut payload = vec![0_u8; 159];
    payload[0..5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[5..13].copy_from_slice(&[0xff; 8]);
    payload[13..17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[17..21].copy_from_slice(&0_u32.to_le_bytes()); // native code 0
    payload[23..27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]); // Locus::Profile
    payload[27..29].copy_from_slice(&1_u16.to_le_bytes()); // role 1
    payload[31..39].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[48..56].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[56..58].copy_from_slice(&[0x1e, 0x00]);
    payload[58..66].copy_from_slice(&1.0_f64.to_le_bytes());
    payload[66..74].copy_from_slice(&2.0_f64.to_le_bytes());
    payload[74..78].copy_from_slice(&[0x01, 0x00, 0x03, 0x00]); // additional profile state
    payload[78..86].copy_from_slice(&[0x10, 0x00, 0x01, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[90..98].copy_from_slice(&[0x10, 0x00, 0x02, 0x00, 0xff, 0xff, 0xff, 0xff]);
    payload[102..108].copy_from_slice(&[0x00, 0x00, 0xfe, 0xff, 0xff, 0xff]);
    // 108..150 is zero; +146 is the record's identity offset (sldprt.md:604) while +150 is the next marker's object index.
    payload[150..154].copy_from_slice(&99_u32.to_le_bytes());
    payload[154..159].copy_from_slice(SKETCH_MARKER);

    assert!(super::super::marker_coordinates(&payload, 0).is_some());
    assert_eq!(super::super::marker_local_id_offset(&payload, 0), Some(146));
}
