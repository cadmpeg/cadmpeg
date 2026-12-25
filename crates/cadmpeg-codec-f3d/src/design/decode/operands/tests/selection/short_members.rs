// SPDX-License-Identifier: Apache-2.0
//! Region selections whose members end before their two last zero words.

use super::{indexed_header, parse_sketch_profile_region_selection, region_member};
use crate::records::topology::sketch_profile::DesignSketchProfileRegionSelection;

/// A selection of the region of curves 70 and 71 with one atomic region of
/// curve 72, whose members have `kind` and the sizes `lens`.
fn frame(kind: u32, lens: [usize; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (class_tag, record) in [
        (*b"266", 100),
        (*b"263", 101),
        (*b"259", 102),
        (*b"327", 103),
    ] {
        indexed_header(&mut bytes, class_tag, record);
    }
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&100u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let member = |bytes: &mut Vec<u8>, id: u32, len: usize| {
        let at = bytes.len();
        region_member(bytes, id, [1, 1, 2]);
        bytes[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        bytes.truncate(at + len);
    };
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    member(&mut bytes, 70, lens[0]);
    member(&mut bytes, 71, lens[1]);
    bytes.push(1);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    member(&mut bytes, 72, lens[2]);
    bytes.push(1);
    indexed_header(&mut bytes, *b"261", 103);
    bytes
}

fn parse(kind: u32, lens: [usize; 3]) -> Option<DesignSketchProfileRegionSelection> {
    parse_sketch_profile_region_selection(&frame(kind, lens), 100, 0)
}

#[test]
fn short_members_of_kind_zero_read_as_the_long_ones() {
    let [short, long] = [32, 40].map(|len| {
        let selection = parse(0, [len; 3]).expect("region selection");
        let atomic = selection.atomic_regions.iter().flat_map(|part| &part.loops);
        selection
            .regions
            .iter()
            .chain(atomic)
            .map(|ring| {
                let members = ring.members.iter().map(|member| {
                    (
                        member.kind,
                        member.curve_primary_id.get(),
                        member.curve_secondary_id,
                        member.incidence_flag,
                        member.incidence_values.map(u32::from),
                    )
                });
                (ring.hole, members.collect::<Vec<_>>())
            })
            .collect::<Vec<_>>()
    });
    let member = |id| (0, id, None, true, [1, 2]);
    assert_eq!(
        short,
        [
            (false, vec![member(70), member(71)]),
            (false, vec![member(72)])
        ]
    );
    assert_eq!(short, long);
}

#[test]
fn members_of_two_sizes_or_of_another_short_kind_are_not_read() {
    for lens in [[32, 40, 40], [40, 32, 40], [32, 32, 40], [40, 40, 32]] {
        assert_eq!(parse(0, lens), None, "{lens:?}");
    }
    for kind in [2, 3] {
        assert!(parse(kind, [40; 3]).is_some());
        assert_eq!(parse(kind, [32; 3]), None);
    }
}
