// SPDX-License-Identifier: Apache-2.0
//! Direction records of active and inactive rectangular-pattern directions.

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

/// A direction selection `23` whose marked reference names record `26`, with
/// `tracked` after the header of record `26` and record `27` after it.
fn selection_stream(selection_zeros: [u8; 10], tracked: &[u8], paired_tracked: bool) -> Vec<u8> {
    let header = |index: u32, class: &[u8; 3]| {
        let mut bytes = 3_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(class);
        bytes.extend_from_slice(&index.to_le_bytes());
        bytes
    };
    let mut bytes = header(23, b"312");
    bytes.extend_from_slice(&selection_zeros);
    bytes.push(1);
    bytes.extend_from_slice(&26_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend(header(23, b"258"));
    bytes.extend(header(26, b"264"));
    bytes.extend_from_slice(tracked);
    if paired_tracked {
        bytes.extend(header(26, b"258"));
    }
    bytes.extend(header(27, b"416"));
    bytes
}

#[test]
fn a_direction_selection_names_the_identity_that_its_tracked_record_stores() {
    use crate::design::decode::sketch::IndexedRecordOffsets;
    let tracked = |zeros: [u8; 10], extra: &[u8]| {
        let mut bytes = zeros.to_vec();
        bytes.extend_from_slice(&39_u64.to_le_bytes());
        bytes.extend_from_slice(extra);
        bytes
    };
    let typed = |selection: (&'static str, u32), tracked: (&'static str, u32)| {
        std::collections::HashMap::from([(23_u64, selection), (26_u64, tracked)])
    };
    let selection = ("5A1BF548-241F-46FD-9FB5-E4B05126EB9D", 1);
    let identity_type = ("90055C05-546C-4EE7-B3C9-3DD922AD0C9C", 0);
    let typed_identity = |bytes: Vec<u8>, types: &std::collections::HashMap<u64, (&str, u32)>| {
        let records = IndexedRecordOffsets::build(&bytes);
        super::super::selection_identity(&bytes, &records, types, 23)
            .map(|identity| (identity.value, identity.offset))
    };
    let types = typed(selection, identity_type);
    let identity = |bytes: Vec<u8>| typed_identity(bytes, &types);
    let bytes = selection_stream([0; 10], &tracked([0; 10], &[]), false);
    let at = bytes
        .windows(7)
        .position(|window| window[4..] == *b"264")
        .unwrap();
    assert_eq!(identity(bytes), Some((39, u64::try_from(at + 21).unwrap())));
    // The tracked record is 29 bytes.
    assert_eq!(
        identity(selection_stream([0; 10], &tracked([0; 10], &[0]), false)),
        None
    );
    // The tracked record has no paired header.
    assert_eq!(
        identity(selection_stream([0; 10], &tracked([0; 10], &[]), true)),
        None
    );
    let mut zeros = [0; 10];
    zeros[4] = 1;
    assert_eq!(
        identity(selection_stream(zeros, &tracked([0; 10], &[]), false)),
        None
    );
    assert_eq!(
        identity(selection_stream([0; 10], &tracked(zeros, &[]), false)),
        None
    );
    // Each record has its registered type.
    let stream = || selection_stream([0; 10], &tracked([0; 10], &[]), false);
    let other = ("00112233-4455-4677-8899-AABBCCDDEEFF", 0);
    assert_eq!(typed_identity(stream(), &typed(other, identity_type)), None);
    assert_eq!(typed_identity(stream(), &typed(selection, other)), None);
    assert_eq!(
        typed_identity(stream(), &typed((selection.0, 0), identity_type)),
        None
    );
}
