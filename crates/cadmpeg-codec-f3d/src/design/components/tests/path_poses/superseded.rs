// SPDX-License-Identifier: Apache-2.0
//! Component paths whose closing occurrence chain the component structure
//! does not contain.

use super::super::super::paths::{current_pose, superseded_paths, superseded_poses};
use super::*;

const MODULE: u64 = 100;
const CHILD: u64 = 200;
const SECOND_MODULE: u64 = 400;
const UNKNOWN: u64 = 999;
const ROOT_INSTANCES: [u64; 2] = [30, 31];

fn old_pose() -> [[f64; 4]; 4] {
    pose(EYE, [2.0, 3.0, 4.0])
}

fn new_pose() -> [[f64; 4]; 4] {
    pose(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [5.0, 6.0, 7.0],
    )
}

/// A path of record `record` with the elements that name `target` alone and
/// the closing chain `chain`.
fn chained(record: u64, target: u64, chain: &[u64], rows: [[f64; 4]; 4]) -> DesignComponentPath {
    let component = if target == LEAF { 159 } else { 100 };
    closing_frame(
        path(
            record,
            &[(component, Kind::Component), (target, Kind::Occurrence)],
            rows,
        ),
        chain,
    )
    .0
}

fn leaf(carriers: &[DesignComponentOccurrence]) -> OccurrenceId {
    instance(carriers, &[100, 500, 600])
}

#[test]
fn a_chain_without_the_present_container_does_not_pose_the_occurrence() {
    let (carriers, components) = fixture(1);
    let stored = project(&carriers, &components, &[]);
    for chain in [
        &[LEAF][..],
        &[SUB_MODULE, LEAF],
        &[MODULE, LEAF],
        &[MODULE, CHILD, LEAF],
    ] {
        let path = chained(900, LEAF, chain, old_pose());
        let projection = project(&carriers, &components, &[path]);
        let id = leaf(&carriers);
        assert_close(world(&projection, &id), world(&stored, &id));
        assert!(
            message(&projection, F3dLossCode::LocalOccurrencePathPoseSuperseded)
                .starts_with("1 component-path carrier(s)")
        );
        for code in [
            F3dLossCode::LocalOccurrencePathPose,
            F3dLossCode::LocalOccurrencePathPoseUnresolved,
        ] {
            assert!(!has(&projection, code));
        }
    }
    let current = chained(900, LEAF, &[MODULE, SUB_MODULE, LEAF], old_pose());
    let projection = project(&carriers, &components, &[current]);
    assert_close(
        world(&projection, &leaf(&carriers)),
        millimetres(old_pose()),
    );
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseSuperseded
    ));
}

#[test]
fn the_path_of_the_present_chain_decides_against_an_older_path() {
    let (carriers, components) = fixture(1);
    let paths = [
        chained(900, LEAF, &[LEAF], old_pose()),
        chained(901, LEAF, &[MODULE, SUB_MODULE, LEAF], new_pose()),
    ];
    let projection = project(&carriers, &components, &paths);
    assert_close(
        world(&projection, &leaf(&carriers)),
        millimetres(new_pose()),
    );
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseSuperseded
    ));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathPoseDisagrees
    ));
}

#[test]
fn a_chain_that_cannot_be_followed_leaves_the_listed_elements_to_decide() {
    let (carriers, components) = fixture(1);
    for chain in [&[UNKNOWN, LEAF][..], &[CHILD]] {
        let path = chained(900, LEAF, chain, old_pose());
        let projection = project(&carriers, &components, &[path]);
        assert_close(
            world(&projection, &leaf(&carriers)),
            millimetres(old_pose()),
        );
        assert!(!has(
            &projection,
            F3dLossCode::LocalOccurrencePathPoseSuperseded
        ));
        assert!(
            message(&projection, F3dLossCode::LocalOccurrencePathChainUnresolved)
                .starts_with("1 component-path carrier(s)")
        );
    }
    let followed = [
        chained(900, LEAF, &[MODULE, SUB_MODULE, LEAF], old_pose()),
        chained(901, LEAF, &[LEAF], old_pose()),
    ];
    let projection = project(&carriers, &components, &followed);
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathChainUnresolved
    ));
}

#[test]
fn a_two_element_path_gives_no_pose_only_without_a_record_of_the_present_chain() {
    let (mut carriers, components) = fixture(1);
    let position = carriers
        .iter()
        .position(|carrier| u64::from(carrier.record_index) == LEAF)
        .unwrap();
    let older = chained(900, LEAF, &[LEAF], old_pose());
    let present = chained(900, LEAF, &[MODULE, SUB_MODULE, LEAF], old_pose());
    let second = chained(901, LEAF, &[MODULE, SUB_MODULE, LEAF], new_pose());
    carriers[position].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: older.frame_bytes.clone(),
        transform: Some(old_pose().try_into().unwrap()),
        superseded: false,
    });
    let id = carriers[position].id.clone();
    for (paths, expected) in [
        (vec![older.clone()], BTreeSet::from([id])),
        (vec![present], BTreeSet::new()),
        (vec![older, second], BTreeSet::new()),
        (vec![], BTreeSet::new()),
    ] {
        assert_eq!(superseded_poses(&paths, &carriers, &components), expected);
    }
}

fn with_root_instances(
    mut components: BTreeMap<String, StreamComponents>,
) -> BTreeMap<String, StreamComponents> {
    components.get_mut(STREAM).unwrap().root_instances = ROOT_INSTANCES.into();
    components
}

#[test]
fn a_root_instance_in_front_of_the_chain_does_not_hide_a_former_container() {
    let (carriers, components) = fixture(1);
    let components = with_root_instances(components);
    let [root, other_root] = ROOT_INSTANCES;
    let id = leaf(&carriers);
    let stored = world(&project(&carriers, &components, &[]), &id);
    for (chain, superseded) in [
        (&[root, MODULE, SUB_MODULE, LEAF][..], false),
        (&[root, LEAF][..], true),
        (&[root, SUB_MODULE, LEAF][..], true),
        (&[root, other_root, MODULE, CHILD, LEAF][..], true),
        (&[MODULE, root, LEAF][..], false),
        (&[root][..], false),
    ] {
        let path = chained(900, LEAF, chain, old_pose());
        let projection = project(&carriers, &components, &[path]);
        let expected = if superseded {
            stored
        } else {
            millimetres(old_pose())
        };
        assert_close(world(&projection, &id), expected);
        assert_eq!(
            has(&projection, F3dLossCode::LocalOccurrencePathPoseSuperseded),
            superseded
        );
    }
}

#[test]
fn a_root_instance_in_front_of_the_chain_leaves_the_outer_instance_selected() {
    let (carriers, components) = fixture(2);
    let components = with_root_instances(components);
    let paths =
        [(900, MODULE, old_pose()), (901, 400, new_pose())].map(|(record, module, rows)| {
            chained(
                record,
                LEAF,
                &[ROOT_INSTANCES[0], module, SUB_MODULE, LEAF],
                rows,
            )
        });
    let projection = project(&carriers, &components, &paths);
    for (module, expected) in [(100, old_pose()), (400, new_pose())] {
        assert_close(
            world(&projection, &instance(&carriers, &[module, 500, 600])),
            millimetres(expected),
        );
    }
    for code in [
        F3dLossCode::LocalOccurrencePathPoseInferred,
        F3dLossCode::LocalOccurrencePathPoseUnresolved,
        F3dLossCode::LocalOccurrencePathPoseSuperseded,
    ] {
        assert!(!has(&projection, code));
    }
}

#[test]
fn a_root_contained_occurrence_ignores_the_pose_of_a_former_container() {
    for (chain, posed) in [
        (&[SECOND_MODULE][..], true),
        (&[SUB_MODULE, SECOND_MODULE][..], false),
    ] {
        let (mut carriers, components) = fixture(2);
        let at = carriers
            .iter()
            .position(|carrier| u64::from(carrier.record_index) == SECOND_MODULE)
            .unwrap();
        let stored = project(&carriers, &components, &[]);
        let path = chained(900, SECOND_MODULE, chain, old_pose());
        carriers[at].current_pose = Some(crate::records::xref::XrefCurrentPose {
            carrier_record_index: 900,
            frame_bytes: path.frame_bytes.clone(),
            transform: Some(old_pose().try_into().unwrap()),
            superseded: false,
        });
        let paths = [path];
        let superseded = superseded_paths(&paths, &carriers, &components);
        assert_eq!(current_pose(&carriers[at], &superseded).is_some(), posed);
        let projection = project(&carriers, &components, &paths);
        let id = instance(&carriers, &[400]);
        let expected = if posed {
            millimetres(old_pose())
        } else {
            world(&stored, &id)
        };
        assert_close(world(&projection, &id), expected);
        assert_eq!(
            has(&projection, F3dLossCode::LocalOccurrenceCurrentPose),
            posed
        );
        assert_eq!(
            has(&projection, F3dLossCode::LocalOccurrencePathPoseSuperseded),
            !posed
        );
        assert!(!has(
            &projection,
            F3dLossCode::LocalOccurrenceCurrentPoseNative
        ));
    }
}

#[test]
fn an_object_snapshot_that_only_an_older_path_names_keeps_its_closing_matrix() {
    let (original, components) = fixture(1);
    let expected = project(&original, &components, &[]);
    let mut carriers = original.clone();
    object_snapshot(
        carriers
            .iter_mut()
            .find(|carrier| u64::from(carrier.record_index) == SUB_MODULE)
            .unwrap(),
    );
    let snapshot = |record, chain: &[u64], rows| {
        closing_frame(
            path(
                record,
                &[
                    (SUB_COMPONENT, Kind::Component),
                    (SUB_MODULE, Kind::Occurrence),
                ],
                rows,
            ),
            chain,
        )
        .0
    };
    let old = snapshot(900, &[SUB_MODULE], old_pose());
    let projection = project(&carriers, &components, std::slice::from_ref(&old));
    let id = instance(&carriers, &[100, 500]);
    assert_close(world(&projection, &id), world(&expected, &id));
    assert_close(
        world(&projection, &leaf(&carriers)),
        world(&expected, &leaf(&carriers)),
    );
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseSuperseded)
            .contains("1 occurrence(s) that no other carrier names")
    );
    for code in [
        F3dLossCode::LocalOccurrenceUnplaced,
        F3dLossCode::LocalOccurrenceObjectPreludeAssumed,
    ] {
        assert!(!has(&projection, code));
    }

    let first = snapshot(901, &[MODULE, SUB_MODULE], new_pose());
    let second = snapshot(902, &[MODULE, SUB_MODULE], old_pose());
    let projection = project(&carriers, &components, &[old.clone(), first.clone()]);
    assert_close(world(&projection, &id), millimetres(new_pose()));
    let projection = project(&carriers, &components, &[old, first, second]);
    assert!(has(&projection, F3dLossCode::LocalOccurrenceUnplaced));
    assert!(
        message(&projection, F3dLossCode::LocalOccurrencePathPoseSuperseded)
            .contains("0 occurrence(s) that no other carrier names")
    );
}
