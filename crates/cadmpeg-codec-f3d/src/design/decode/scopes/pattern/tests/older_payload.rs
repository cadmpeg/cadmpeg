use super::{distribution_inputs, distribution_payload, DesignParameterScope};
use crate::records::feature::patterns::{
    DesignRectangularPatternConstruction, DesignRectangularPatternDirection,
    DesignRectangularPatternDistribution,
};

const TYPE_GUID: &[u8] = b"D91D429C-1BB5-4640-B49F-69AF14F463E9";

/// The payload of `distribution_payload` in the older form: without the
/// sentinel and four zero bytes of the prefix and without the zero run and the
/// sentinel of the block.
fn older(total: u8, typed: bool) -> Vec<u8> {
    let mut bytes = distribution_payload(1, None, total);
    // The block sentinel, the block zero run, then the end of the prefix run.
    bytes.drain(154..158);
    bytes.drain(138..146);
    bytes.drain(55..63);
    if typed {
        let references = [24, 39, 79, 90, 103, 114]
            .into_iter()
            .chain((0..18).map(|index| 179 + 11 * index))
            .collect::<Vec<_>>();
        for at in references.into_iter().rev() {
            assert_eq!(bytes[at], 1, "reference at {at}");
            let mut type_guid = 36_u32.to_le_bytes().to_vec();
            type_guid.extend_from_slice(TYPE_GUID);
            bytes.splice(at + 9..at + 9, type_guid);
        }
    }
    bytes
}

fn parse(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &DesignRectangularPatternConstruction,
    directions: &[DesignRectangularPatternDirection],
) -> Option<DesignRectangularPatternDistribution> {
    super::super::exact_rectangular_pattern_distribution(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        construction,
        directions,
        &crate::design::decode::meta::StreamTypes::default(),
    )
}

#[test]
fn the_older_payload_states_its_distance_type_in_both_reference_spellings() {
    let (scope, construction, direction) = distribution_inputs();
    for typed in [false, true] {
        for total in [0, 1] {
            let bytes = older(total, typed);
            // A direction record that is not read does not hide the block.
            for directions in [&[direction][..], &[]] {
                let stated = parse(&bytes, &scope, &construction, directions)
                    .unwrap_or_else(|| panic!("typed {typed}, total {total}"));
                assert_eq!(stated.total_extent.value, total == 1);
                let at = usize::try_from(stated.total_extent.offset).unwrap();
                assert_eq!(bytes[at], total);
                assert!(stated.symmetric.value);
                assert_eq!(stated.compute_option.value, 2);
            }
        }
    }
}

#[test]
fn an_older_payload_whose_counts_do_not_close_is_not_read() {
    let (scope, construction, direction) = distribution_inputs();
    let bytes = older(0, false);
    // The prefix zeros, the leading byte, the Compute option, the distance
    // type, the entry count, and the instance count.
    for (offset, value) in [(50, 1), (125, 2), (130, 3), (138, 2), (139, 3), (175, 14)] {
        let mut corrupt = bytes.clone();
        corrupt[offset] = value;
        assert!(
            parse(&corrupt, &scope, &construction, &[direction]).is_none(),
            "offset {offset}"
        );
    }
}
