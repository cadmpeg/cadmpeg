// SPDX-License-Identifier: Apache-2.0
use super::CompleteBodyIndex;

#[test]
fn historical_region_faces_follow_complete_ownership_hierarchy() {
    use cadmpeg_f3d_native::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    let topology = AsmHistoricalTopology {
        body_regions: vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![2],
        }]
        .into(),
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3, 4],
        }]
        .into(),
        shell_faces: vec![
            AsmHistoricalRelation {
                owner_ref: 3,
                member_refs: vec![7, 5],
            },
            AsmHistoricalRelation {
                owner_ref: 4,
                member_refs: vec![6, 7],
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };

    let bodies = CompleteBodyIndex::new(&topology);
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Body, 1),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Region, 2),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Shell, 3),
        Some(vec![5, 7])
    );
}
