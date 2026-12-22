use super::rectangular_pattern_direction_frame;

#[test]
fn rectangular_pattern_compact_spacing_direction_validates_links_and_sense() {
    let mut bytes = rectangular_pattern_direction_frame(8, [0.0, 0.0, 4.0]);
    bytes[89..93].copy_from_slice(&7u32.to_le_bytes());
    bytes.remove(194);
    bytes.drain(93..117);
    let parse =
        |bytes: &[u8]| super::super::exact_rectangular_pattern_direction(bytes, 0, 195, 20, 23, 10);
    let direction = parse(&bytes).expect("compact spacing direction");
    assert_eq!(direction.entity_kind, 7);
    assert_eq!(
        direction.origin,
        crate::test_support::reals([-2.0, 1.0, 0.5])
    );
    assert_eq!(
        direction.displacement,
        crate::test_support::reals([0.0, 0.0, 4.0])
    );
    assert_eq!(
        direction.direction().unwrap().as_raw(),
        &cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert_eq!(direction.origin_offset, 25);
    assert_eq!(direction.displacement_offset, 49);
    assert_eq!(direction.selection_record_index, 23);
    for offset in [
        11, 73, 89, 93, 97, 98, 108, 110, 114, 125, 133, 143, 155, 159, 160, 170, 171, 172, 173,
        183, 184, 185, 196, 202,
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset] ^= 1;
        assert!(parse(&corrupt).is_none(), "offset {offset}");
    }
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end]).is_none());
    }
    assert!(
        super::super::exact_rectangular_pattern_direction(&bytes, 0, 195, 20, 24, 10).is_none()
    );
    assert!(
        super::super::exact_rectangular_pattern_direction(&bytes, 0, 195, 20, 23, 11).is_none()
    );
    bytes[65..73].copy_from_slice(&(-4.0f64).to_le_bytes());
    assert_eq!(
        parse(&bytes).unwrap().direction().unwrap().as_raw(),
        &cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
    );
}

/// The compact spacing frame with each reference in the 51-byte typed
/// spelling.
#[test]
fn typed_compact_spacing_direction_reads_the_same_fields() {
    let mut bytes = rectangular_pattern_direction_frame(8, [2.0, 0.0, 0.0]);
    bytes[89..93].copy_from_slice(&7u32.to_le_bytes());
    bytes.remove(194);
    bytes.drain(93..117);
    let parse = |bytes: &[u8], paired_at| {
        super::super::exact_rectangular_pattern_direction(bytes, 0, paired_at, 20, 23, 10)
    };
    let plain = parse(&bytes, 195).expect("compact spacing direction");
    let mut type_guid = 36u32.to_le_bytes().to_vec();
    type_guid.extend_from_slice(b"5A1BF548-241F-46FD-9FB5-E4B05126EB9D");
    for reference in [184, 172, 159, 114, 97] {
        let tail = reference + 9;
        bytes.splice(tail..tail, type_guid.iter().copied());
    }
    assert_eq!(parse(&bytes, 395), Some(plain));
    for offset in [
        93, 97, 98, 148, 150, 154, 205, 223, 239, 240, 290, 292, 343, 344, 345,
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset] ^= 1;
        assert!(parse(&corrupt, 395).is_none(), "offset {offset}");
    }
}
