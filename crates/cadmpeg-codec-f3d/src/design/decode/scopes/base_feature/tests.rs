// SPDX-License-Identifier: Apache-2.0
//! The Base Feature scope that a timeline object owns, with body runs whose
//! references state their type.

use super::paste_groups::{MoveGroup, MoveGroups, Placement};
use super::{
    placed_bodies, timeline_body_owners, timeline_owned_base_feature, PasteNodes,
    BODY_TO_COMPONENT_TYPE_GUID, NULL_GUID, PASTE_BODIES_TYPE_GUID,
};
use crate::design::decode::body_consumers::REMOVE_BODY_TYPE_GUID;
use crate::loss::F3dLossCode;
use crate::test_support::{
    indexed_header, lp_utf16, push_marked_reference, push_reference_u64, typed_local_reference,
};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::records::feature::base_feature::{
    DesignBaseFeatureConstruction, DesignMovePlacements, DesignMovedBody, DesignPasteSource,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
use cadmpeg_f3d_native::records::presentation::{
    BODY_PRESENTATION_TYPE_GUID, BROWSER_NODE_TYPE_GUID,
};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::{LossKind, LossNote};
use cadmpeg_test_support::bytes::push_lp;
use std::collections::HashMap;

const OWNER: u32 = 50;
const SCOPE: u32 = 51;
const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const BASE_FEATURE_TYPE: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";

fn owned_scope(start: usize, reference_count: usize) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#51",
        DesignFeatureKind::BaseFeature,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = u64_from_index(start);
            draft.reference_count_offset = u64_from_index(reference_count);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.kind_offset + 96;
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The construction of the scope that an object of the type `owner_type` owns
/// with two bodies, 71 and 72 as parameter bodies and 61 and 62 as results.
/// The object names the body groups 81 and 82.
fn owned(
    owner_type: &str,
    paired: bool,
    nodes: &PasteNodes,
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossKind>) {
    let mut tail = vec![0; 28];
    lp_utf16(&mut tail, NULL_GUID);
    owned_with_tail(owner_type, paired, nodes, &tail)
}

/// As [`owned`], with the bytes `tail` after the reference to the scope.
fn owned_with_tail(
    owner_type: &str,
    paired: bool,
    nodes: &PasteNodes,
    tail: &[u8],
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossKind>) {
    let (construction, notes) = owned_notes(owner_type, paired, nodes, tail);
    let codes = notes.into_iter().map(|note| note.code).collect();
    (construction, codes)
}

fn owned_notes(
    owner_type: &str,
    paired: bool,
    nodes: &PasteNodes,
    tail: &[u8],
) -> (Option<DesignBaseFeatureConstruction>, Vec<LossNote>) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", OWNER);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    typed_local_reference(&mut bytes, 81, GROUP_TYPE);
    typed_local_reference(&mut bytes, 82, GROUP_TYPE);
    typed_local_reference(&mut bytes, u64::from(SCOPE), BASE_FEATURE_TYPE);
    bytes.extend_from_slice(tail);
    if paired {
        indexed_header(&mut bytes, *b"264", OWNER);
    }
    let start = bytes.len();
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    for body in [71, 72, 61, 62] {
        typed_local_reference(&mut bytes, body, BODY_PRESENTATION_TYPE_GUID);
        bytes.extend_from_slice(&[0; 4]);
    }
    let reference_count = bytes.len();
    bytes.resize(reference_count + 512, 0);
    let scope = owned_scope(start, reference_count);
    let row = |guid| {
        crate::design::test_support::segment_type(
            "f3d:Design1/MetaStream.dat:design-type#0".into(),
            0,
            guid,
            1,
            vec![u64::from(OWNER)],
        )
    };
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let owners = timeline_body_owners(&bytes, &records, [row(owner_type)].iter());
    for second in [
        PASTE_BODIES_TYPE_GUID,
        BODY_TO_COMPONENT_TYPE_GUID,
        GROUP_TYPE,
    ] {
        let types = [row(owner_type), row(second)];
        assert!(timeline_body_owners(&bytes, &records, types.iter()).is_empty());
    }
    let mut losses = Vec::new();
    let construction = crate::test_support::with_decode_context(|ctx| {
        timeline_owned_base_feature(
            ctx,
            View::over_retained(&bytes),
            &scope,
            &owners[&SCOPE],
            nodes,
            &mut losses,
        )
        .unwrap()
    });
    (construction, losses)
}

fn sources_of_groups(sources: &[(u64, u64)]) -> PasteNodes {
    PasteNodes {
        groups: sources
            .iter()
            .map(|&(group, entity_suffix)| {
                let source = DesignPasteSource {
                    entity_suffix,
                    node_guid_offset: 0,
                };
                (group, source)
            })
            .collect::<HashMap<_, _>>(),
        ..PasteNodes::default()
    }
}

#[test]
fn a_paste_reads_typed_body_runs_and_the_sources_of_its_groups() {
    let paired = F3dLossCode::FeatureOwnedBodyPairingAssumed.kind();
    let unresolved = F3dLossCode::FeaturePasteSourcesUnresolved.kind();
    for (owner_type, groups, sources, losses) in [
        (
            PASTE_BODIES_TYPE_GUID,
            &[(81, 91), (82, 92)][..],
            &[91, 92][..],
            &[&paired, &paired][..],
        ),
        (
            PASTE_BODIES_TYPE_GUID,
            &[(81, 91)][..],
            &[][..],
            &[&paired, &unresolved][..],
        ),
        (
            BODY_TO_COMPONENT_TYPE_GUID,
            &[(81, 91), (82, 92)][..],
            &[][..],
            &[&paired][..],
        ),
    ] {
        let (construction, charged) = owned(owner_type, true, &sources_of_groups(groups));
        let construction = construction.expect("the two body runs");
        assert_eq!(construction.timeline_owner(), Some(OWNER));
        assert!(construction.body_entity_suffixes().eq([61, 62]));
        assert!(
            construction
                .copy_source_suffixes()
                .eq(sources.iter().copied()),
            "{owner_type} {groups:?}"
        );
        assert!(
            charged.iter().eq(losses.iter().copied()),
            "{owner_type} {groups:?} {charged:?}"
        );
    }
}

#[test]
fn an_object_without_a_paired_header_reads_no_typed_body_runs() {
    for owner_type in [PASTE_BODIES_TYPE_GUID, BODY_TO_COMPONENT_TYPE_GUID] {
        assert_eq!(
            owned(owner_type, false, &PasteNodes::default()),
            (None, vec![]),
            "{owner_type}"
        );
    }
}

const REMOVAL_KEY: &str = "12345678-1234-1234-1234-123456789abc";
const JOINT_ORIGIN_TYPE: &str = "02E8AA49-08B8-439C-A8C7-221BE20143D8";

/// The tail of a paste object that names the removal scopes 83 and 84 and the
/// lists `moved` of joint origins and joints, and stores the key `key`.
fn removal_tail(moved: &[u8], key: &str) -> Vec<u8> {
    let mut tail = vec![0; 12];
    tail.extend_from_slice(&2_u32.to_le_bytes());
    for scope in [83, 84] {
        typed_local_reference(&mut tail, scope, REMOVE_BODY_TYPE_GUID);
    }
    tail.extend_from_slice(moved);
    lp_utf16(&mut tail, key);
    tail
}

/// Nodes whose groups 81 and 82 name the bodies 91 and 92 with the placements
/// `placements`, and whose removal scopes remove the bodies of the groups
/// `removed`.
fn moving_groups(placements: &[Placement; 2], removed: [u64; 2]) -> PasteNodes {
    let source = |value| Located { value, offset: 7 };
    let groups = [(81, 91), (82, 92)].into_iter().zip(placements);
    PasteNodes {
        moves: MoveGroups {
            groups: groups
                .map(|((group, body), placement)| {
                    let source = source(body);
                    let placement = placement.clone();
                    (group, MoveGroup { source, placement })
                })
                .collect(),
            removals: [83, 84].into_iter().zip(removed).collect(),
        },
        ..PasteNodes::default()
    }
}

fn equal() -> Placement {
    Placement::Between {
        object: 50,
        placements: Box::new(placements(SketchPlacementMatrix::IDENTITY)),
    }
}

/// The placement `target` and the identity as the placement of the source.
fn placements(target: SketchPlacementMatrix) -> DesignMovePlacements {
    DesignMovePlacements {
        target: Located {
            value: target,
            offset: 8,
        },
        source: Located {
            value: SketchPlacementMatrix::IDENTITY,
            offset: 9,
        },
    }
}
const EMPTY_LISTS: [u8; 12] = [0; 12];

fn moved(nodes: &PasteNodes, tail: &[u8]) -> (Vec<DesignMovedBody>, Vec<LossKind>) {
    let (construction, losses) = owned_with_tail(PASTE_BODIES_TYPE_GUID, true, nodes, tail);
    let construction = construction.expect("the two body runs");
    (construction.moved_bodies().to_vec(), losses)
}

#[test]
fn a_cut_paste_without_entries_takes_its_sources_from_its_groups() {
    let paired = F3dLossCode::FeatureOwnedBodyPairingAssumed.kind();
    let source = |value| Located { value, offset: 7 };
    let placed = |value| DesignMovedBody::placed(source(value), None);
    let unplaced = |value| DesignMovedBody::unplaced(source(value));
    let shift = crate::test_support::translation(3.0, 0.0, 0.0);
    let apart = placements(shift.try_into().unwrap());
    let last_place = crate::test_support::translation(1.0e-12, 0.0, 0.0);
    let near = placements(last_place.try_into().unwrap());
    let between = |object, placements| Placement::Between {
        object,
        placements: Box::new(placements),
    };
    for (placements, bodies) in [
        ([equal(), equal()], [placed(91), placed(92)]),
        ([Placement::Kept, equal()], [placed(91), placed(92)]),
        (
            [equal(), between(50, apart)],
            [placed(91), DesignMovedBody::between(source(92), apart)],
        ),
        ([between(50, near), equal()], [placed(91), placed(92)]),
        ([between(49, apart), equal()], [unplaced(91), placed(92)]),
        ([Placement::Unread, equal()], [unplaced(91), placed(92)]),
    ] {
        let nodes = moving_groups(&placements, [81, 82]);
        assert_eq!(
            moved(&nodes, &removal_tail(&EMPTY_LISTS, REMOVAL_KEY)),
            (bodies.to_vec(), vec![paired.clone(), paired.clone()]),
            "{placements:?}"
        );
    }
}

#[test]
fn a_cut_paste_whose_removals_name_other_bodies_states_no_source() {
    let losses = vec![
        F3dLossCode::FeatureOwnedBodyPairingAssumed.kind(),
        F3dLossCode::FeaturePasteSourcesUnresolved.kind(),
    ];
    let tail = removal_tail(&EMPTY_LISTS, REMOVAL_KEY);
    for removed in [[82, 81], [81, 81], [81, 85]] {
        assert_eq!(
            moved(&moving_groups(&[equal(), equal()], removed), &tail),
            (vec![], losses.clone()),
            "{removed:?}"
        );
    }
}

/// The lists of `origins` moved joint origins with the map flag `flag` and
/// `map`, and of `joints` joints, and the closing word `last`.
fn moved_lists((origins, joints): (u32, u32), flag: u8, map: &[u8], last: u32) -> Vec<u8> {
    let mut lists = origins.to_le_bytes().to_vec();
    for _ in 0..origins {
        typed_local_reference(&mut lists, 31, JOINT_ORIGIN_TYPE);
        for path in [&[32, 33][..], &[32][..]] {
            let count = u32::try_from(path.len()).unwrap();
            lists.extend_from_slice(&count.to_le_bytes());
            for &occurrence in path {
                typed_local_reference(&mut lists, occurrence, GROUP_TYPE);
            }
            typed_local_reference(&mut lists, 34, GROUP_TYPE);
        }
        lists.push(flag);
        lists.extend_from_slice(map);
    }
    lists.extend_from_slice(&joints.to_le_bytes());
    for _ in 0..joints {
        typed_local_reference(&mut lists, 35, GROUP_TYPE);
    }
    lists.extend_from_slice(&last.to_le_bytes());
    lists
}

#[test]
fn a_cut_paste_reports_each_list_of_objects_that_move_with_its_bodies() {
    let nodes = moving_groups(&[equal(), equal()], [81, 82]);
    let origins = "the joint origins that move with the bodies (2 in timeline object 50, DR-5490)";
    let joints = "the joints that move with the bodies (3 in timeline object 50, DR-5490)";
    for (counts, omitted) in [
        ((0, 0), &[][..]),
        ((2, 0), &[origins][..]),
        ((0, 3), &[joints][..]),
        ((2, 3), &[origins, joints][..]),
    ] {
        let tail = removal_tail(&moved_lists(counts, 1, &[], 0), REMOVAL_KEY);
        let (construction, notes) = owned_notes(PASTE_BODIES_TYPE_GUID, true, &nodes, &tail);
        assert_eq!(construction.expect("a paste").moved_bodies().len(), 2);
        let stated = notes
            .iter()
            .filter(|note| note.code == F3dLossCode::FeatureDesignOperandOmitted.kind())
            .map(|note| {
                let text = note.message.strip_suffix('.').unwrap();
                text.rsplit_once(" does not state ").unwrap().1
            })
            .collect::<Vec<_>>();
        assert_eq!(stated, omitted, "{counts:?}");
    }
}

#[test]
fn a_cut_paste_closes_on_its_removal_key_after_the_moved_joint_origins() {
    let nodes = moving_groups(&[equal(), equal()], [81, 82]);
    let read = |tail: &[u8]| moved(&nodes, tail).0.len();
    for (lists, key, bodies) in [
        (moved_lists((1, 1), 1, &[], 0), REMOVAL_KEY, 2),
        (moved_lists((1, 1), 0, &[0; 128], 0), REMOVAL_KEY, 2),
        (moved_lists((1, 1), 2, &[], 0), REMOVAL_KEY, 0),
        (moved_lists((1, 1), 0, &[], 0), REMOVAL_KEY, 0),
        (moved_lists((1, 1), 1, &[], 1), REMOVAL_KEY, 0),
        (vec![0; 13], REMOVAL_KEY, 0),
    ] {
        assert_eq!(read(&removal_tail(&lists, key)), bodies, "{lists:?}");
    }
    let mut one_removal = removal_tail(&EMPTY_LISTS, REMOVAL_KEY);
    one_removal[12] = 1;
    assert_eq!(read(&one_removal), 0);
}

#[test]
fn owned_body_runs_reads_inline_typed_body_references() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for body in [71u64, 61] {
        typed_local_reference(&mut bytes, body, BODY_PRESENTATION_TYPE_GUID);
    }
    let reference_count = bytes.len();
    bytes.resize(reference_count + 128, 0);
    let scope = owned_scope(0, reference_count);
    let owner = super::TimelineBodyOwner {
        record: OWNER,
        body_count: 1,
        groups_at: 0,
        reference_offset: 0,
        paired: false,
        pastes: true,
        keeps_sources: true,
        tail: None,
    };
    let decoded = crate::test_support::with_decode_context(|ctx| {
        super::owned_body_runs::decode(ctx, View::over_retained(&bytes), &scope, owner).unwrap()
    });
    let runs = decoded.expect("inline-typed body runs");
    assert_eq!(
        runs.parameter_bodies
            .iter()
            .map(|entry| entry.value)
            .collect::<Vec<_>>(),
        [71]
    );
    assert_eq!(
        runs.bodies
            .iter()
            .map(|entry| entry.value)
            .collect::<Vec<_>>(),
        [61]
    );
}

#[test]
fn owned_body_runs_reads_paired_inline_typed_body_references() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for body in [71u64, 61] {
        typed_local_reference(&mut bytes, body, BODY_PRESENTATION_TYPE_GUID);
    }
    let reference_count = bytes.len();
    bytes.resize(reference_count + 128, 0);
    let scope = owned_scope(0, reference_count);
    let owner = super::TimelineBodyOwner {
        record: OWNER,
        body_count: 1,
        groups_at: 0,
        reference_offset: 0,
        paired: true,
        pastes: true,
        keeps_sources: true,
        tail: None,
    };
    let decoded = crate::test_support::with_decode_context(|ctx| {
        super::owned_body_runs::decode(ctx, View::over_retained(&bytes), &scope, owner).unwrap()
    });
    let runs = decoded.expect("paired inline-typed body runs");
    assert!(runs.typed);
    assert_eq!(runs.end, reference_count);
    assert_eq!(
        runs.parameter_bodies
            .iter()
            .map(|entry| entry.value)
            .collect::<Vec<_>>(),
        [71]
    );
    assert_eq!(
        runs.bodies
            .iter()
            .map(|entry| entry.value)
            .collect::<Vec<_>>(),
        [61]
    );
}

const PASSIVE: u32 = 74;

/// The one-body frame with the compact count field `01 00 00 00 00 flag
/// repeat`, in a class pair without an envelope of its own. Body 61 has the
/// passive reference 74 and the result 76.
fn compact_count_frame(flag: u8, repeat: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"411", SCOPE);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for body in [61, u64::from(PASSIVE)] {
        bytes.push(1);
        bytes.extend_from_slice(&body.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, flag, repeat]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, PASSIVE);
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(&75_u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 76);
    bytes.extend_from_slice(&[0; 8]);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 75);
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    lp_utf16(&mut bytes, "Base Feature");
    bytes.resize(314, 0);
    bytes
}

#[test]
fn a_compact_count_field_can_set_the_flag_of_its_null_reference() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#51",
        DesignFeatureKind::BaseFeature,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 314;
            draft.paired_byte_offset = 314;
            draft.reference_count_offset = 190;
            draft.reference_members = ReferenceRun::located(vec![Located {
                value: 75,
                offset: 195,
            }]);
            draft.kind_offset = 213;
            draft.feature_ordinal_offset = 237;
        })
        .unwrap();
    let read = |scope: &DesignParameterScope, flag: u8, repeat: u8| {
        let bytes = compact_count_frame(flag, repeat);
        let read = super::exact_base_feature_construction(&bytes, scope)?;
        Some((
            read.body_entity_suffixes().collect::<Vec<_>>(),
            read.null_reference_flag_offset(),
        ))
    };
    assert_eq!(read(&scope, 0, 0), Some((vec![61], None)));
    assert_eq!(read(&scope, 1, 0), Some((vec![61], Some(59))));
    assert_eq!(read(&scope, 2, 0), None);
    assert_eq!(read(&scope, 1, 1), None);

    scope
        .try_edit(|draft| {
            draft.class_tag = "360".to_owned().try_into().unwrap();
            draft.paired_class_tag = "258".to_owned().try_into().unwrap();
        })
        .unwrap();
    assert_eq!(read(&scope, 0, 0), Some((vec![61], None)));
    assert_eq!(read(&scope, 1, 0), None);
}

/// The construction of a scope with one body that is based on faces. The object
/// has the type `owner_type`. The scope names the parameter body 71 and the
/// browser node 75, which names the body 61 and the scope `creator`.
fn based_on_faces(
    owner_type: &str,
    creator: u32,
    nodes: u32,
) -> Option<DesignBaseFeatureConstruction> {
    const NODE: u32 = 75;
    const RESULT: u32 = 77;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", OWNER);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut bytes, 81);
    push_reference_u64(&mut bytes, u64::from(SCOPE));
    bytes.extend_from_slice(&[0; 28]);
    indexed_header(&mut bytes, *b"264", OWNER);
    indexed_header(&mut bytes, *b"302", NODE);
    bytes.extend_from_slice(&[0; 10]);
    lp_utf16(&mut bytes, REMOVAL_KEY);
    bytes.extend_from_slice(&[0, 1]);
    push_reference_u64(&mut bytes, 61);
    push_reference_u64(&mut bytes, u64::from(creator));
    let start = bytes.len();
    indexed_header(&mut bytes, *b"301", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_lp(&mut bytes, "TagBodyBasedOnFaces");
    push_lp(&mut bytes, "IntrinsicMetaTypebool");
    bytes.push(1);
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 1]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut bytes, 71);
    bytes.push(0);
    push_reference_u64(&mut bytes, u64::from(RESULT));
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&nodes.to_le_bytes());
    push_reference_u64(&mut bytes, u64::from(NODE));
    let reference_count = bytes.len();
    bytes.resize(reference_count + 512, 0);
    let mut scope = owned_scope(start, reference_count);
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![RESULT]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.kind_offset + 96;
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let row = |guid, record: u32| {
        crate::design::test_support::segment_type(
            "f3d:Design1/MetaStream.dat:design-type#0".into(),
            0,
            guid,
            1,
            vec![u64::from(record)],
        )
    };
    let types = [row(owner_type, OWNER), row(BROWSER_NODE_TYPE_GUID, NODE)];
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let owners = timeline_body_owners(&bytes, &records, types.iter());
    let nodes = PasteNodes {
        placed: placed_bodies(&bytes, &records, types.iter()),
        ..PasteNodes::default()
    };
    crate::test_support::with_decode_context(|ctx| {
        timeline_owned_base_feature(
            ctx,
            View::over_retained(&bytes),
            &scope,
            &owners[&SCOPE],
            &nodes,
            &mut Vec::new(),
        )
        .unwrap()
    })
}

/// f3d.md: the scope names the parameter body and the browser node of the
/// result body, and the node names the scope as its creator.
#[test]
fn a_body_to_component_scope_based_on_faces_states_the_body_of_its_node() {
    let construction =
        based_on_faces(BODY_TO_COMPONENT_TYPE_GUID, SCOPE, 1).expect("the body of the node");
    assert_eq!(construction.timeline_owner(), Some(OWNER));
    assert!(construction.body_entity_suffixes().eq([61]));
    for (owner_type, creator, nodes) in [
        (PASTE_BODIES_TYPE_GUID, SCOPE, 1),
        (BODY_TO_COMPONENT_TYPE_GUID, OWNER, 1),
        (BODY_TO_COMPONENT_TYPE_GUID, SCOPE, 2),
    ] {
        assert_eq!(based_on_faces(owner_type, creator, nodes), None);
    }
}

#[test]
fn a_browser_node_that_the_stream_holds_twice_places_no_body() {
    const NODE: u32 = 75;
    let mut node = Vec::new();
    indexed_header(&mut node, *b"302", NODE);
    node.extend_from_slice(&[0; 10]);
    lp_utf16(&mut node, REMOVAL_KEY);
    node.extend_from_slice(&[0, 1]);
    push_reference_u64(&mut node, 61);
    push_reference_u64(&mut node, u64::from(SCOPE));
    let types = [crate::design::test_support::segment_type(
        "f3d:Design1/MetaStream.dat:design-type#0".into(),
        0,
        BROWSER_NODE_TYPE_GUID,
        1,
        vec![u64::from(NODE)],
    )];
    for (copies, placed) in [(1, 1), (2, 0)] {
        let bytes = node.repeat(copies);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        assert_eq!(
            placed_bodies(&bytes, &records, types.iter()).len(),
            placed,
            "{copies} copies"
        );
    }
}
