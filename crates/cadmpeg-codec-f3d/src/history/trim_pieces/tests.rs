// SPDX-License-Identifier: Apache-2.0
//! The numbers of the pieces of a trimmed face.

use super::partition;
use crate::history_records::{AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology};
use crate::records::feature::surface_ops::{DesignSurfaceTrimPartition, DesignSurfaceTrimPiece};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

/// A state whose faces, `(slot, token integer)`, carry the name `6` under
/// Design reference 304. A face that occurs twice has two names.
fn state(faces: &[(i64, u32)]) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: faces.iter().map(|(slot, _)| *slot).collect(),
        persistent_subentity_tags: faces
            .iter()
            .zip(0..)
            .map(
                |(&(entity_ref, token_integer), ordinal)| AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref,
                    selector: 1,
                    token: "6".into(),
                    token_integer,
                    discriminator: 0,
                    design_references: vec![304].into(),
                    ordinal,
                },
            )
            .collect(),
        ..AsmHistoricalTopology::default()
    }
}

fn piece(number: u32, token: &str) -> DesignSurfaceTrimPiece {
    DesignSurfaceTrimPiece {
        region_ordinal: 0,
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

/// The names of a second face, `7`, do not count for the face `6`.
#[test]
fn each_divided_face_has_its_own_piece_count() {
    let both = |six: &[(i64, u32)], seven: &[(i64, u32)]| {
        let (mut both, mut other) = (state(six), state(seven));
        both.faces.append(&mut other.faces);
        for mut tag in other.persistent_subentity_tags {
            tag.token = "7".into();
            both.persistent_subentity_tags.push(tag);
        }
        both
    };
    let before = both(&[(75, 0)], &[(76, 0)]);
    let after = both(&[(12, 2)], &[(13, 2)]);
    let removed = [piece(1, "6"), piece(1, "7"), piece(3, "7")];
    let read = removed
        .iter()
        .map(|piece| partition(piece, &removed, &before, &after))
        .map(|found| found.map(|found| (found.face_slot, found.piece_count)))
        .collect::<Vec<_>>();
    assert_eq!(read, [Some((75, 2)), Some((76, 3)), Some((76, 3))]);
}

#[test]
fn the_pieces_of_an_earlier_piece_have_the_numbers_from_one() {
    assert_eq!(read(&[2], &[(42, 1)], &[(6, 1)]), Some((42, 2)));
    assert_eq!(read(&[2], &[(42, 2)], &[(6, 1)]), Some((42, 2)));
    assert_eq!(read(&[1], &[(6, 2)], &[(6, 2)]), Some((6, 2)));
    assert_eq!(read(&[3], &[(42, 2)], &[(6, 2)]), None);
    // Two pieces of an earlier division carry the name.
    assert_eq!(read(&[2], &[(42, 1), (43, 2)], &[(42, 1), (43, 2)]), None);
}

#[test]
fn the_first_name_of_a_face_of_two_pieces_takes_the_piece_number() {
    // A first trim leaves the pieces 3 and 2 as one face.
    assert_eq!(read(&[1], &[(42, 0)], &[(42, 3), (42, 2)]), Some((42, 3)));
    // A second trim divides this face, and each piece keeps the name 2.
    let before = [(42, 3), (42, 2)];
    assert_eq!(read(&[2], &before, &[(6, 1), (6, 2)]), Some((42, 2)));
    assert_eq!(read(&[2], &before, &[(6, 1), (6, 4)]), None);
    assert_eq!(read(&[2], &before, &[(6, 1)]), None);
}

#[test]
fn a_negative_design_reference_names_no_divided_face() {
    let mut removed = piece(1, "6");
    removed.design_references = vec![304, -305];
    let changed = |mut state: AsmHistoricalTopology| {
        state.faces.push(99);
        let mut tag = state.persistent_subentity_tags[0].clone();
        tag.entity_ref = 99;
        tag.token_integer = 0;
        tag.design_references = vec![-305].into();
        state.persistent_subentity_tags.push(tag);
        state
    };
    let removed = [removed];
    let read = partition(
        &removed[0],
        &removed,
        &changed(state(&[(75, 0)])),
        &changed(state(&[(12, 2)])),
    );
    assert_eq!(
        read,
        Some(DesignSurfaceTrimPartition {
            face_slot: 75,
            piece_count: 2,
        })
    );
}

#[test]
fn numbers_that_are_no_partition_give_no_piece_count() {
    // A missing number, a removed piece that remains, and two faces with the
    // name before the trim.
    assert_eq!(read(&[1], &[(12, 0)], &[(12, 3)]), None);
    assert_eq!(read(&[1], &[(12, 0)], &[(12, 1)]), None);
    assert_eq!(read(&[1], &[(12, 0), (13, 0)], &[(12, 2)]), None);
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
