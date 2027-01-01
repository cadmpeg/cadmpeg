// SPDX-License-Identifier: Apache-2.0
//! The forms of a rectangular-pattern direction record.

use super::{rectangular_pattern_direction_frame, typed_references};
use crate::test_support::push_marked_reference;

const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#10";

/// Each direction form of the 220-byte frame `plain`, with the length up to
/// its paired header.
fn forms(plain: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let edited = |bytes: &[u8], edit: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = bytes.to_vec();
        edit(&mut bytes);
        bytes
    };
    let linked_at = |bytes: &mut Vec<u8>, at: usize| {
        let mut links = Vec::new();
        push_marked_reference(&mut links, 60);
        push_marked_reference(&mut links, 70);
        bytes.splice(at..at + 2, links);
    };
    let linked = |bytes: &mut Vec<u8>| linked_at(bytes, 108);
    let spacing = edited(plain, &|bytes| bytes.insert(93, 0));
    let linked_flagged = edited(&spacing, &|bytes| linked_at(bytes, 133));
    let compact_extent = edited(plain, &|bytes| {
        bytes.drain(93..117);
    });
    let compact = edited(&compact_extent, &|bytes| {
        bytes.remove(170);
    });
    let linked_spacing = edited(&compact_extent, &linked);
    let linked_extent = edited(&compact, &linked);
    let typed_compact = typed_references(compact.clone(), vec![97, 114, 159, 172, 184]);
    let typed_linked = typed_references(
        linked_extent.clone(),
        vec![97, 108, 119, 134, 179, 192, 204],
    );
    vec![
        (220, plain.to_vec()),
        (221, spacing),
        (241, linked_flagged),
        (196, compact_extent),
        (195, compact),
        (216, linked_spacing),
        (215, linked_extent),
        (395, typed_compact),
        (495, typed_linked),
    ]
}

#[test]
fn each_direction_form_states_the_direction_of_each_entity_kind() {
    for (selection_kind, displacement) in [(8, [0.0, -2.0, 0.0]), (16, [0.0, -1.0, 0.0])] {
        for entity_kind in [6_u32, 7, 8, 9, 10, 11] {
            let mut plain = rectangular_pattern_direction_frame(selection_kind, displacement);
            plain[89..93].copy_from_slice(&entity_kind.to_le_bytes());
            for (length, bytes) in forms(&plain) {
                let direction = super::super::exact_rectangular_pattern_direction(
                    &bytes, 0, length, 20, 23, 10,
                );
                let Some(direction) = direction else {
                    assert!(
                        !matches!(entity_kind, 7 | 8 | 10),
                        "kind {entity_kind} in the {length}-byte form"
                    );
                    continue;
                };
                assert!(matches!(entity_kind, 7 | 8 | 10));
                assert_eq!(direction.entity_kind, entity_kind);
                assert_eq!(direction.selection_record_index, 23);
                let unit = cadmpeg_ir::math::Vector3::from(
                    direction.direction().expect("direction of the pattern"),
                );
                assert_eq!([unit.x, unit.y, unit.z], [0.0, -1.0, 0.0]);

                let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
                let losses =
                    super::super::linked_direction_losses(&bytes, &records, SCOPE, &[direction]);
                let linked = matches!(length, 215 | 216 | 241 | 495);
                assert_eq!(losses.len(), usize::from(linked), "{length}-byte form");
                for loss in losses {
                    assert_eq!(
                        loss.code,
                        crate::loss::F3dLossCode::FeatureRectangularPatternDirectionLinksNative
                            .kind()
                    );
                    for id in [SCOPE, "60 and 70", "direction record 20"] {
                        assert!(loss.message.contains(id), "{}", loss.message);
                    }
                }
            }
        }
    }
}
