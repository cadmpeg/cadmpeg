//! Compact edge-selection and reference-list tests.

use super::edge_vector_payload;
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::resolved_features::selections::compact_edge_component_path_at;
use crate::resolved_features::selections::compact_edge_selection_at;
use crate::resolved_features::selections::compact_surface_selection_at;
use cadmpeg_test_support::bytes::push_fields;

#[test]
fn a_one_entry_compact_id_vector_reads_its_identifier() {
    let compact_id = |tail: &[u8]| {
        let mut payload = edge_vector_payload(30, 1);
        payload.extend_from_slice(&7u16.to_le_bytes());
        payload.extend_from_slice(tail);
        payload
    };
    let sentinel = {
        let mut tail = vec![0; 16];
        tail.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
        tail
    };
    let object_end = {
        let mut tail = vec![0; 8];
        tail.extend_from_slice(&0x8004u16.to_le_bytes());
        tail
    };
    assert_eq!(
        compact_edge_selection_at(&compact_id(&sentinel), 12),
        Some(vec![7])
    );
    assert_eq!(
        compact_edge_selection_at(&compact_id(&object_end), 12),
        Some(vec![7])
    );
}

#[test]
fn compact_edge_selection_rejects_unbounded_counts_and_short_headers() {
    let mut payload = edge_vector_payload(40, u32::MAX);
    assert_eq!(compact_edge_selection_at(&payload, 12), None);
    assert_eq!(compact_edge_component_path_at(&payload, 12), None);

    payload[..16].copy_from_slice(&MARKER_VALUE);
    assert_eq!(compact_edge_selection_at(&payload, 0), None);
    assert_eq!(compact_edge_component_path_at(&payload, 0), None);
    assert_eq!(compact_surface_selection_at(&payload, 0), None);
}

#[test]
fn a_component_path_is_read_from_compact_wide_and_shortened_entries() {
    const FIRST: u16 = 0x8130;
    const SECOND: u16 = 0x8131;
    const SIGNATURE: [u8; 12] = [0x2a, 0x81, 0x2c, 1, 7, 0, 0, 0, 0x24, 1, 0xd3, 0x48];
    let entry = |instance: u16, tail: &[u8]| {
        let mut bytes = u32::from(instance).to_le_bytes().to_vec();
        bytes.extend(SIGNATURE);
        bytes.extend(tail);
        bytes
    };
    let mut terminal = Vec::new();
    push_fields(
        &mut terminal,
        "01 00*7 4a 80 00 00 u16:0x8132 37 00 u32:9 01 00 00 00 00*12",
    );
    let compact = |id: u8| vec![id, 0, 0, 0];
    let wide = |id: u8| vec![0, 0, 0, 0, id, 0, 0, 0];
    for (first, second, first_id) in [
        (compact(41), compact(42), Some(41)),
        (wide(41), wide(42), Some(41)),
        (Vec::new(), compact(42), None),
    ] {
        let mut payload = edge_vector_payload(30, 3);
        payload.extend(entry(FIRST, &first));
        payload.extend(entry(SECOND, &second));
        payload.extend(&terminal);
        let components = compact_edge_component_path_at(&payload, 12).unwrap();
        let read = components
            .iter()
            .map(|component| (component.instance, component.local_id))
            .collect::<Vec<_>>();
        assert_eq!(read, [(Some(FIRST), first_id), (Some(SECOND), Some(42))]);
    }
}
