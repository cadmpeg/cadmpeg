// SPDX-License-Identifier: Apache-2.0
use super::relation_classes::relation_frame;
use crate::design::decode::sketch::decode_pattern_definition;
use crate::design::decode::sketch::parse_classed_sketch_relation;
use crate::design::decode::sketch::SketchRelationClass;
use crate::design::test_support::push_genesis_block;
use crate::design::test_support::push_reference;
use crate::metastream::next_indexed_record_offset;

fn tested_parse_classed_sketch_relation(
    payload: &[u8],
    class: SketchRelationClass,
) -> Option<crate::design::decode::sketch::ParsedSketchRelation> {
    parse_classed_sketch_relation(payload, class).unwrap()
}

#[test]
fn variable_width_relation_uses_counted_runs_and_next_record_boundary() {
    // The eleven-byte reference form puts each pair at fifteen bytes: the
    // reference at `marker`, its relation ordinal four bytes later.
    let mut record = vec![0u8; 127];
    record[0..4].copy_from_slice(&3u32.to_le_bytes());
    record[4..7].copy_from_slice(b"286");
    record[7..11].copy_from_slice(&1239u32.to_le_bytes());
    record[19] = 1;
    record[20..24].copy_from_slice(&3u32.to_le_bytes());
    for (marker, reference) in [(24, 1224u32), (39, 1228), (54, 1236)] {
        record[marker] = 1;
        record[marker + 1..marker + 9].copy_from_slice(&u64::from(reference).to_le_bytes());
    }
    record[35..39].copy_from_slice(&3u32.to_le_bytes());
    record[50..54].copy_from_slice(&1u32.to_le_bytes());
    // Offset 69 is the base level's property-block presence byte; the
    // `ParentNode` reference follows it.
    record[70] = 1;
    record[71..79].copy_from_slice(&1041u64.to_le_bytes());
    record[81..89].copy_from_slice(&4u64.to_le_bytes());
    record[89..93].copy_from_slice(&3u32.to_le_bytes());
    for (marker, reference) in [(93, 1224u32), (104, 1228), (115, 1236)] {
        record[marker] = 1;
        record[marker + 1..marker + 9].copy_from_slice(&u64::from(reference).to_le_bytes());
    }
    let mut bytes = record.clone();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"277");
    bytes.extend_from_slice(&1240u32.to_le_bytes());

    assert_eq!(next_indexed_record_offset(&bytes, 11), Some(127));
    let parsed = tested_parse_classed_sketch_relation(&record, SketchRelationClass::Plain).unwrap();
    assert_eq!(
        parsed
            .members
            .iter()
            .map(|row| row.reference.value)
            .collect::<Vec<_>>(),
        [1224, 1228, 1236]
    );
    assert_eq!(
        parsed
            .members
            .iter()
            .map(|row| row.relation_ordinal)
            .collect::<Vec<_>>(),
        [3, 1, 0]
    );
    let empty_members: [u32; 0] = [];
    assert_eq!(
        parsed
            .auxiliary_references
            .iter()
            .map(|row| row.value)
            .collect::<Vec<_>>(),
        empty_members
    );
    assert_eq!(parsed.owner_reference, 1041);
    assert_eq!(parsed.state, 4);
    assert_eq!(parsed.state_offset, 81);
    assert_eq!(parsed.entity_genesis, None);
    assert_eq!(
        parsed
            .return_members
            .iter()
            .map(|row| row.value)
            .collect::<Vec<_>>(),
        [1224, 1228, 1236]
    );
    assert_eq!(parsed.parsed_end, 127);
}

#[test]
fn genesis_relation_parses_rectangular_pattern_auxiliary_run() {
    let mut auxiliary = Vec::new();
    push_reference(&mut auxiliary, 0);
    auxiliary.extend_from_slice(&[0u8; 10]);
    auxiliary.extend_from_slice(&3u32.to_le_bytes());
    push_reference(&mut auxiliary, 464);
    auxiliary.extend_from_slice(&[0u8; 6]);
    for value in [1.0f64, 0.0, 0.0, 3.0] {
        auxiliary.extend_from_slice(&value.to_le_bytes());
    }
    push_reference(&mut auxiliary, 470);
    auxiliary.extend_from_slice(&[0u8; 6]);
    auxiliary.extend_from_slice(&1u32.to_le_bytes());
    push_reference(&mut auxiliary, 467);
    auxiliary.extend_from_slice(&[0u8; 6]);
    for value in [0.0f64, 1.0, 0.0, 0.5] {
        auxiliary.extend_from_slice(&value.to_le_bytes());
    }
    push_reference(&mut auxiliary, 473);
    auxiliary.extend_from_slice(&[0u8; 6]);
    let record = genesis_relation_record(
        &[(352, 3), (353, 1), (442, 0), (445, 0)],
        2,
        &auxiliary,
        201,
        0x2000_0000,
        &[353, 352, 442, 445],
    );
    let mut parsed =
        tested_parse_classed_sketch_relation(&record, SketchRelationClass::RectangularPattern)
            .unwrap();
    assert_eq!(
        parsed
            .members
            .iter()
            .map(|row| row.relation_ordinal)
            .collect::<Vec<_>>(),
        [3, 1, 0, 0]
    );
    assert_eq!(
        parsed
            .auxiliary_references
            .iter()
            .map(|row| row.value)
            .collect::<Vec<_>>(),
        [464, 470, 467, 473]
    );
    assert!(matches!(
        parsed.class_members,
        super::super::RelationClassMembers::Rectangular {
            reference_count: 0,
            ..
        }
    ));
    assert_eq!(parsed.state, 0x2000_0000);
    let Some(crate::records::sketch_relations::SketchPatternDefinition::Rectangular { directions }) =
        decode_pattern_definition(&record, &mut parsed)
    else {
        panic!("expected rectangular pattern definition");
    };
    assert_eq!(directions[0].evaluated_count.get(), 3);
    assert_eq!(directions[0].count_parameter, Some(464));
    assert_eq!(directions[0].direction.get(), [1.0, 0.0, 0.0]);
    assert_eq!(directions[0].evaluated_distance.get(), 3.0);
    assert_eq!(directions[0].distance_parameter, Some(470));
    assert_eq!(directions[1].evaluated_count.get(), 1);
    assert_eq!(directions[1].count_parameter, Some(467));
    assert_eq!(directions[1].direction.get(), [0.0, 1.0, 0.0]);
    assert_eq!(directions[1].evaluated_distance.get(), 0.5);
    assert_eq!(directions[1].distance_parameter, Some(473));
}

fn genesis_relation_record(
    members: &[(u32, u32)],
    genesis: u64,
    auxiliary: &[u8],
    owner: u32,
    mask: u64,
    returns: &[u32],
) -> Vec<u8> {
    let mut body = Vec::new();
    push_genesis_block(&mut body, genesis);
    body.extend_from_slice(auxiliary);
    let mut out = relation_frame(members, &body, owner, mask, returns);
    out.extend_from_slice(&[0u8; 4]);
    out
}

#[test]
fn indexed_record_header_requires_a_complete_class_header() {
    use crate::metastream::indexed_record_header_at;

    let index_at = |bytes: &[u8], at: usize| {
        indexed_record_header_at(bytes, at).map(|header| header.record_index)
    };
    let header = [3, 0, 0, 0, b'2', b'5', b'7', 42, 0, 0, 0];
    assert_eq!(index_at(&header, 0), Some(42));
    for (offset, byte) in [(0, 2), (4, b'x'), (5, 0), (6, b' ')] {
        let mut invalid = header;
        invalid[offset] = byte;
        assert_eq!(index_at(&invalid, 0), None);
    }
    for length in 0..header.len() {
        assert_eq!(index_at(&header[..length], 0), None);
    }
    assert_eq!(index_at(&header, usize::MAX), None);
}
