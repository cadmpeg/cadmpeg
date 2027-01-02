// SPDX-License-Identifier: Apache-2.0
//! The input face that is tagged with the record index of an operand.

use super::deleted_group::{bind_operation, named_by_references, named_in_part};
use super::prior_feature::deletion_topologies;
use crate::history::cache::SnapshotCache;
use crate::history::face_operand_history::{select_tagged_face, FaceOperandBatch, FaceOperandPlan};
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    changed_boundary_operand, drafted_histories, face_operand_21, four_face_bounded_operand,
    tetrahedron_topology,
};
use crate::test_support::with_decode_context;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPickTags, AsmHistoricalTopology};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossKind;

type Tags<'a> = &'a [(AsmHistoricalEntityKind, i64, &'a [u32])];

/// The faces and the loss codes of the operand with record index 21 of an
/// operation of `kind` that changes face 100 and turns `states.0` into
/// `states.1`, where the input state also holds `tags`.
fn select_between(
    kind: DesignFeatureKind,
    operand: DesignFaceOperand,
    (mut previous, result): (AsmHistoricalTopology, AsmHistoricalTopology),
    tags: Tags<'_>,
) -> (Vec<i64>, Vec<LossKind>) {
    for &(entity_kind, entity_ref, picks) in tags {
        previous.pick_tags.push(AsmHistoricalPickTags {
            entity_ref,
            entity_kind,
            picks: picks.to_vec(),
        });
    }
    bind_operation(kind, operand, (previous, result), &[100])
}

/// [`select_between`] for an operation that deletes no face, where the faces
/// 100 to 103 carry the names that the recipe gives them.
fn select(
    kind: DesignFeatureKind,
    operand: DesignFaceOperand,
    tags: Tags<'_>,
) -> (Vec<i64>, Vec<LossKind>) {
    let (_, named) = named_by_references(tetrahedron_topology(), [0, 1, 2, 3]);
    select_between(kind, operand, (named.clone(), named), tags)
}

#[test]
fn an_operand_takes_the_one_input_face_tagged_with_its_record() {
    use AsmHistoricalEntityKind::{Edge, Face};

    for kind in [
        DesignFeatureKind::MoveFace,
        DesignFeatureKind::OffsetFaces,
        DesignFeatureKind::Draft,
        DesignFeatureKind::Shell,
    ] {
        let bound = |face: i64| {
            let tags = [
                (Edge, 10, &[21][..]),
                (Face, 99 + face, &[4][..]),
                (Face, 100 + face, &[5, 21][..]),
            ];
            select(kind.clone(), four_face_bounded_operand(), &tags)
        };
        // The recipe binds the complete boundary of face 100.
        assert_eq!(bound(1), (vec![101], vec![]), "{kind:?}");
        assert_eq!(bound(2), (vec![102], vec![]), "{kind:?}");
    }
}

#[test]
fn several_tagged_faces_and_a_tagged_edge_leave_the_recipe_reading() {
    use AsmHistoricalEntityKind::{Edge, Face};

    for kind in [DesignFeatureKind::MoveFace, DesignFeatureKind::OffsetFaces] {
        let bound = |tags: Tags<'_>| select(kind.clone(), four_face_bounded_operand(), tags);
        assert_eq!(bound(&[(Edge, 10, &[21])]), (vec![100], vec![]));
        assert_eq!(
            bound(&[(Face, 101, &[21]), (Face, 102, &[21])]),
            (vec![100], vec![])
        );
        let unread = |tags: Tags<'_>| select(kind.clone(), changed_boundary_operand(), tags);
        assert_eq!(unread(&[]), (vec![], vec![]));
        assert_eq!(unread(&[(Face, 101, &[21])]), (vec![101], vec![]));
    }
}

#[test]
fn a_tagged_delete_face_member_needs_no_deletion_count() {
    use AsmHistoricalEntityKind::Face;

    let delete = |operand, deleted, tags: Tags<'_>| {
        select_between(
            DesignFeatureKind::DeleteFace,
            operand,
            deletion_topologies(deleted),
            tags,
        )
    };
    let unread = || face_operand_21(1, &[0, -1, 3]);
    let assumed = vec![F3dLossCode::FeatureDeleteFaceTransitionFacesAssumed.kind()];
    assert_eq!(delete(unread(), 101, &[]), (vec![101], assumed));
    assert_eq!(
        delete(unread(), 101, &[(Face, 101, &[21])]),
        (vec![101], vec![])
    );
    // The names of the recipe give kept faces only.
    let (named, _) = named_in_part(&[100, 102]);
    assert_eq!(
        delete(named, 101, &[(Face, 101, &[21])]),
        (vec![101], vec![])
    );
}

#[test]
fn the_face_of_a_tag_is_reported_as_one_that_the_names_do_not_give() {
    let mut topology = tetrahedron_topology();
    topology.pick_tags.push(AsmHistoricalPickTags {
        entity_ref: 101,
        entity_kind: AsmHistoricalEntityKind::Face,
        picks: vec![21],
    });
    let mut operand = four_face_bounded_operand();
    let mut batch = FaceOperandBatch::default();
    select_tagged_face(
        &mut operand,
        &topology,
        &crate::history::topology_cache::TopologyQueryCache::default(),
        &mut SnapshotCache::default(),
        0,
        &mut batch.withdrawals,
    );
    let plan = FaceOperandPlan {
        operand_groups: &[],
        recipe_record_indices: FastMap::default(),
        independent: true,
    };
    let expected = [(operand.id.clone(), 101)].into_iter().collect();
    let read = with_decode_context(|decode| {
        plan.finish(
            decode,
            vec![batch],
            std::slice::from_mut(&mut operand),
            &[],
            &[],
            &drafted_histories([]),
        )
    })
    .unwrap();
    assert_eq!(read.unnamed_faces, expected);
}
