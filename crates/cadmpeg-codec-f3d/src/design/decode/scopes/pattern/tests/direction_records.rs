// SPDX-License-Identifier: Apache-2.0
//! Direction records of active and inactive rectangular-pattern directions.

use crate::design::test_support::selection_envelope_head;

#[test]
fn an_inactive_direction_keeps_its_stored_record_out_of_the_direction_list() {
    use crate::records::feature::patterns::{
        DesignRectangularPatternConstruction, DesignRectangularPatternConstructionWire,
    };
    let construction = |v_count, v_extent| {
        DesignRectangularPatternConstruction::try_from(DesignRectangularPatternConstructionWire {
            u_count: 4,
            v_count,
            u_extent: 0.5,
            v_extent,
            owner_record_indices: [50, 51, 52, 53],
            value_offsets: [0; 4],
            instances: None,
            instance_search_cap: None,
            directions: Vec::new(),
            secondary_direction: None,
            distribution: None,
        })
        .unwrap()
    };
    let x = super::super::exact_rectangular_pattern_direction(
        &super::spacing_direction_frame(),
        0,
        221,
        20,
        23,
        10,
    )
    .unwrap();
    let mut y = x;
    y.record_index = 30;
    let records = |construction| {
        super::super::active_direction_records(&construction, vec![x, y])
            .iter()
            .map(|record| record.record_index)
            .collect::<Vec<_>>()
    };
    // Direction two with count one keeps its distance.
    assert_eq!(records(construction(1, 0.5)), [20]);
    // Direction two with a zero distance is coincident.
    assert_eq!(records(construction(3, 0.0)), [20]);
    assert_eq!(records(construction(3, 0.5)), [20, 30]);
    let one = super::super::active_direction_records(&construction(1, 0.5), vec![x]);
    assert_eq!(one.len(), 1);
}

/// A persistent entity selection `23` whose nested reference names record
/// `nested`, with the identity record `26` holding `identity` and record `27`
/// after it; `paired` headers with index `23` close the selection.
fn selection_stream(nested: u32, identity: &[u8], paired: usize) -> Vec<u8> {
    use crate::test_support::indexed_header;
    let mut bytes = selection_envelope_head(
        *b"369",
        23,
        nested,
        None,
        1,
        "2b40eee7-408c-429b-9216-8b6f7e9a62c9",
    );
    for _ in 0..paired {
        indexed_header(&mut bytes, *b"257", 23);
    }
    indexed_header(&mut bytes, *b"306", 24);
    indexed_header(&mut bytes, *b"359", 25);
    indexed_header(&mut bytes, *b"360", 26);
    bytes.extend_from_slice(identity);
    indexed_header(&mut bytes, *b"400", 27);
    bytes
}

#[test]
fn a_direction_selection_names_the_identity_of_its_compact_identity_record() {
    use crate::metastream::IndexedRecordOffsets;
    let selection = ("5A1BF548-241F-46FD-9FB5-E4B05126EB9D", 1);
    let tracked = ("90055C05-546C-4EE7-B3C9-3DD922AD0C9C", 0);
    let other = ("00112233-4455-4677-8899-AABBCCDDEEFF", 0);
    let types = |selection, tracked| {
        crate::design::decode::meta::StreamTypes::from_iter([
            (23_u64, selection),
            (26_u64, tracked),
        ])
    };
    let compact = |value: u64| {
        let mut bytes = vec![0; 10];
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes
    };
    let identity = |bytes: Vec<u8>, types: crate::design::decode::meta::StreamTypes<'_>| {
        let records = IndexedRecordOffsets::build(&bytes);
        super::super::selection_identity(&bytes, &records, &types, 23)
            .map(|identity| (identity.value, identity.offset))
    };
    let bytes = selection_stream(26, &compact(39), 1);
    let at = bytes
        .windows(7)
        .position(|window| window[4..] == *b"360")
        .unwrap();
    assert_eq!(
        identity(bytes, types(selection, tracked)),
        Some((39, u64::try_from(at + 21).unwrap()))
    );
    let stream = || selection_stream(26, &compact(39), 1);
    // Each record has its registered type and version.
    for (selection, tracked) in [
        (other, tracked),
        ((selection.0, 0), tracked),
        (selection, other),
        (selection, (tracked.0, 1)),
    ] {
        assert_eq!(identity(stream(), types(selection, tracked)), None);
    }
    // The nested reference names record 26, the selection has one paired
    // header, and the identity is the compact form.
    assert_eq!(
        identity(
            selection_stream(30, &compact(39), 1),
            types(selection, tracked)
        ),
        None
    );
    assert_eq!(
        identity(
            selection_stream(26, &compact(39), 2),
            types(selection, tracked)
        ),
        None
    );
    let mut expanded = compact(0);
    expanded.extend_from_slice(&7_u64.to_le_bytes());
    expanded.extend_from_slice(&39_u64.to_le_bytes());
    assert_eq!(
        identity(
            selection_stream(26, &expanded, 1),
            types(selection, tracked)
        ),
        None
    );
}

#[test]
fn an_axis_selection_names_an_axis_or_a_sketch_curve() {
    use crate::metastream::IndexedRecordOffsets;
    let entity = |identities: &[u64]| {
        let mut identity = vec![0; 10];
        for value in identities {
            identity.extend_from_slice(&value.to_le_bytes());
        }
        let bytes = selection_stream(26, &identity, 1);
        let records = IndexedRecordOffsets::build(&bytes);
        let entity = super::super::exact_axis_entity(&bytes, &records, 23)?;
        let value = |located: crate::records::identity::Located<u64>| located.value;
        Some((
            entity.identity.value,
            entity.curve.map(value),
            entity.curve_secondary.map(value),
        ))
    };
    assert_eq!(entity(&[458]), Some((458, None, None)));
    assert_eq!(entity(&[0, 494, 120]), Some((494, Some(120), None)));
    assert_eq!(entity(&[7, 494, 120]), Some((494, Some(120), Some(7))));
    assert_eq!(entity(&[458, 494]), None);
}
