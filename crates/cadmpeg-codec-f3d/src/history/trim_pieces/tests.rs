// SPDX-License-Identifier: Apache-2.0
//! The numbers of the pieces of a trimmed face.

use super::partition;
use crate::history_records::{AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology};
use crate::records::feature::surface_ops::{DesignSurfaceTrimPartition, DesignSurfaceTrimPiece};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

/// A state whose faces, `(slot, token integer)`, carry the name `6` under
/// Design reference 304.
fn state(faces: &[(i64, u32)]) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: faces.iter().map(|(slot, _)| *slot).collect(),
        persistent_subentity_tags: faces
            .iter()
            .map(
                |&(entity_ref, token_integer)| AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref,
                    selector: 1,
                    token: "6".into(),
                    token_integer,
                    design_references: vec![304],
                    ordinal: 0,
                },
            )
            .collect(),
        ..AsmHistoricalTopology::default()
    }
}

fn piece(number: u32, token: &str) -> DesignSurfaceTrimPiece {
    DesignSurfaceTrimPiece {
        target_ordinal: 0,
        record_index: 400 + number,
        token: token.into(),
        number: number.try_into().unwrap(),
        design_references: vec![304],
        partition: None,
    }
}

fn read(removed: &[u32], before: &[(i64, u32)], after: &[(i64, u32)]) -> Option<(i64, u32)> {
    let removed = removed
        .iter()
        .map(|number| piece(*number, "6"))
        .collect::<Vec<_>>();
    let found = partition(&removed[0], &removed, &state(before), &state(after));
    found.map(
        |DesignSurfaceTrimPartition {
             face_slot,
             piece_count,
         }| (face_slot, piece_count),
    )
}

#[test]
fn removed_and_remaining_numbers_give_the_piece_count() {
    assert_eq!(read(&[1], &[(75, 0)], &[(12, 2)]), Some((75, 2)));
    assert_eq!(read(&[2], &[(12, 0)], &[(12, 1)]), Some((12, 2)));
    assert_eq!(
        read(&[3, 1], &[(12, 0)], &[(12, 2), (13, 4)]),
        Some((12, 4))
    );
}

#[test]
fn numbers_that_are_no_partition_give_no_piece_count() {
    // A missing number, a removed piece that remains, two faces with the name
    // before the trim, and a face that is a piece already.
    assert_eq!(read(&[1], &[(12, 0)], &[(12, 3)]), None);
    assert_eq!(read(&[1], &[(12, 0)], &[(12, 1)]), None);
    assert_eq!(read(&[1], &[(12, 0), (13, 0)], &[(12, 2)]), None);
    assert_eq!(read(&[1], &[(12, 1)], &[(12, 2)]), None);
    assert_eq!(
        partition(
            &piece(1, "7"),
            &[piece(1, "7")],
            &state(&[(12, 0)]),
            &state(&[(12, 2)])
        ),
        None
    );
}
