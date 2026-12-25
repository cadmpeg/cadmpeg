// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use crate::features::{chain_order, feature_id, navigator, Kind, Navigator};
use crate::layout::{
    feature_predecessor, group_member_slots as slots, group_mirror_slots as mirror, reference_plane,
};
use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{cluster_and_map, part_body, type_table, Object};

const CLASSES: [&str; 4] = [
    "PartObject",
    "GrouFeatureObject",
    "JMPartOwner",
    "ReferencePlaneObject",
];
/// The mirror plane of [`mirror_group`].
const PLANE: u32 = 600;

fn put(body: &mut Vec<u8>, at: usize, value: u32) {
    if body.len() < at + 4 {
        body.resize(at + 4, 0);
    }
    body[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// A part with the function `function` after the item `previous`.
fn part(id: u32, function: &str, previous: u32) -> Object {
    let mut body = part_body(function);
    let end = body.len();
    put(&mut body, end + feature_predecessor::PREVIOUS, previous);
    Object {
        id,
        form: 0,
        flags: 0,
        body,
    }
}

/// A pattern group that lists `members` after the item `previous`.
fn pattern_group(id: u32, members: &[u32], previous: u32) -> Object {
    const NAME: &[u8] = b"JMUserDefinedPatternFunction\0";
    let mut body = vec![0; 239];
    let count_at = body.len() - 4;
    put(&mut body, count_at, u32::try_from(NAME.len()).unwrap());
    body.extend_from_slice(NAME);
    let end = body.len();
    put(&mut body, end + slots::TAG, slots::TAG_VALUE);
    put(
        &mut body,
        end + slots::COUNT,
        u32::try_from(members.len()).unwrap(),
    );
    put(&mut body, end + slots::MARK, slots::MARK_VALUE);
    for (index, &member) in members.iter().enumerate() {
        put(&mut body, end + slots::FIRST_MEMBER + 20 * index, member);
    }
    put(&mut body, end + 52 + 20 * members.len(), previous);
    Object {
        id,
        form: 1,
        flags: 0,
        body,
    }
}

/// A result list in the form of `count_before` and `stride` bytes, with
/// `front` bytes before its count.
fn result_list(front: usize, (first, stride): (usize, usize), ids: &[u32]) -> Vec<u8> {
    let mut body = vec![0; front];
    put(&mut body, front, u32::try_from(ids.len()).unwrap());
    for (index, &id) in ids.iter().enumerate() {
        put(&mut body, front + first + stride * index, id);
    }
    body
}

/// A mirror group with the result list `results`, which copies `seeds` after
/// the part `previous`.
fn mirror_group(id: u32, results: Vec<u8>, seeds: &[u32], previous: u32) -> Object {
    const NAME: &[u8] = b"JMMirrorCopyFunction\0";
    let mut body = results;
    body.resize(220, 0);
    body.extend_from_slice(&u32::try_from(NAME.len()).unwrap().to_le_bytes());
    body.extend_from_slice(NAME);
    let end = body.len();
    put(&mut body, end + feature_predecessor::PREVIOUS, previous);
    put(&mut body, end + mirror::PLANE, PLANE);
    put(&mut body, end + mirror::TAG, mirror::TAG_VALUE);
    put(
        &mut body,
        end + mirror::COUNT,
        u32::try_from(seeds.len()).unwrap(),
    );
    put(&mut body, end + mirror::MARK, mirror::MARK_VALUE);
    for (index, &seed) in seeds.iter().enumerate() {
        put(&mut body, end + mirror::FIRST_SEED + 20 * index, seed);
    }
    Object {
        id,
        form: 1,
        flags: 0,
        body,
    }
}

/// A group with no function name that lists `ids`.
fn result_group(id: u32, form: (usize, usize), ids: &[u32]) -> Object {
    Object {
        id,
        form: 1,
        flags: 0,
        body: result_list(85, form, ids),
    }
}

/// The plane x = 20 mm.
fn plane() -> Object {
    let mut body = vec![0; reference_plane::NORMAL + 24 - 8];
    body[reference_plane::POINT - 8..reference_plane::POINT]
        .copy_from_slice(&0.02_f64.to_le_bytes());
    body[reference_plane::NORMAL - 8..reference_plane::NORMAL]
        .copy_from_slice(&1.0_f64.to_le_bytes());
    Object {
        id: PLANE,
        form: 3,
        flags: 0,
        body,
    }
}

/// A part owner that states the last built feature `last`.
fn owner(last: u32) -> Object {
    use crate::layout::part_owner_rollback as rollback;
    let mut body = b"JMTransmigrateAssocFunction\0".to_vec();
    let end = body.len();
    put(&mut body, end + rollback::MARKER, 16);
    put(&mut body, end + rollback::FLAGS, 0x8000_0000);
    put(&mut body, end + rollback::LAST_FEATURE, last);
    Object {
        id: 500,
        form: 2,
        flags: 0,
        body,
    }
}

fn read<T>(objects: &[Object], with: impl Fn(&Cluster<'_>, &TypeTable) -> T) -> T {
    let (bytes, map) = cluster_and_map(objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&CLASSES, &[])).unwrap();
    with(&cluster, &types)
}

/// Each listed object with the members of its group, if it is a group.
type Order = Vec<(u32, Option<Vec<u32>>)>;

/// The objects in the feature order, each with the members of a folder, and
/// the last built feature.
fn order(objects: &[Object]) -> (Order, u32) {
    let Navigator::Features { listed, last, .. } = read(objects, navigator) else {
        panic!("expected chain order");
    };
    let entries = listed
        .into_iter()
        .map(|entry| {
            let members = match entry.kind {
                Kind::Folder(members) => members,
                _ => None,
            };
            (entry.object, members)
        })
        .collect();
    (entries, last)
}

fn ids(objects: &[Object]) -> Vec<u32> {
    order(objects).0.into_iter().map(|(id, _)| id).collect()
}

/// A protrusion and three holes, in the chain 90, 40, 10, 20.
fn holes() -> Vec<Object> {
    vec![
        part(10, "JMHoleFunction", 40),
        part(20, "JMHoleFunction", 10),
        part(40, "JMHoleFunction", 90),
        part(90, "JMProtrusionFunction", 0),
    ]
}

#[test]
fn a_pattern_group_is_a_folder_over_the_parts_that_it_lists() {
    let mut objects = holes();
    objects.push(pattern_group(300, &[40, 10], 90));
    assert_eq!(
        order(&objects).0,
        vec![
            (90, None),
            (300, Some(vec![40, 10])),
            (40, None),
            (10, None),
            (20, None),
        ]
    );
}

#[test]
fn a_pattern_group_can_follow_another_pattern_group() {
    let mut objects = holes();
    objects.push(pattern_group(300, &[20], 310));
    objects.push(pattern_group(310, &[40, 10], 90));
    assert_eq!(ids(&objects), vec![90, 310, 40, 10, 300, 20]);
}

#[test]
fn a_pattern_group_can_start_the_chain() {
    let objects = [
        part(10, "JMProtrusionFunction", 0),
        part(20, "JMHoleFunction", 10),
        pattern_group(300, &[10, 20], 0),
    ];
    assert_eq!(ids(&objects), vec![300, 10, 20]);
}

#[test]
fn a_pattern_group_that_contradicts_the_chain_has_no_place() {
    for (members, previous) in [
        (&[40, 20][..], 90),
        (&[10, 40][..], 90),
        (&[40, 10][..], 20),
        (&[40, 99][..], 90),
        (&[][..], 90),
    ] {
        let mut objects = holes();
        objects.push(pattern_group(300, members, previous));
        assert_eq!(
            ids(&objects),
            vec![90, 40, 10, 20],
            "{members:?} {previous}"
        );
    }
}

#[test]
fn a_truncated_pattern_group_has_no_place() {
    let mut objects = holes();
    let mut group = pattern_group(300, &[40, 10], 90);
    group.body.pop();
    objects.push(group);
    assert_eq!(ids(&objects), vec![90, 40, 10, 20]);
}

#[test]
fn pattern_groups_that_share_a_member_have_no_place() {
    let mut objects = holes();
    objects.push(pattern_group(300, &[40, 10], 90));
    objects.push(pattern_group(310, &[10, 20], 40));
    assert_eq!(ids(&objects), vec![90, 40, 10, 20]);
}

#[test]
fn a_pattern_group_with_no_stated_predecessor_has_a_place() {
    let mut objects = holes();
    objects.push(pattern_group(300, &[40, 10], 0));
    assert_eq!(ids(&objects), vec![90, 300, 40, 10, 20]);
}

#[test]
fn a_mirror_group_replaces_the_part_that_it_created() {
    for form in [(5, 13), (16, 16)] {
        let mut objects = holes();
        objects.push(plane());
        objects.push(mirror_group(400, result_list(85, form, &[10]), &[40], 40));
        assert_eq!(ids(&objects), vec![90, 40, 400, 20], "{form:?}");
    }
}

#[test]
fn a_mirror_group_replaces_the_parts_of_its_result_group() {
    for form in [(5, 13), (16, 16)] {
        let mut objects = holes();
        objects.push(plane());
        objects.push(pattern_group(300, &[40], 90));
        objects.push(result_group(410, form, &[20, 10]));
        objects.push(mirror_group(
            400,
            result_list(85, (5, 13), &[410]),
            &[300],
            40,
        ));
        assert_eq!(ids(&objects), vec![90, 300, 40, 400], "{form:?}");
        assert_eq!(order(&objects).1, 0);
        objects.push(owner(20));
        assert_eq!(order(&objects).1, 400, "{form:?}");
    }
}

#[test]
fn a_mirror_group_stands_for_its_parts_and_their_result_group() {
    let apart = |objects: &[Object]| {
        let Navigator::Features { sections, .. } = read(objects, navigator) else {
            panic!("expected chain order");
        };
        sections.apart
    };
    let mut direct = holes();
    direct.push(plane());
    assert_eq!(apart(&direct), Vec::<u32>::new());
    direct.push(mirror_group(
        400,
        result_list(85, (5, 13), &[10]),
        &[40],
        40,
    ));
    assert_eq!(apart(&direct), vec![10]);

    let mut nested = holes();
    nested.push(plane());
    nested.push(result_group(410, (5, 13), &[20, 10]));
    nested.push(mirror_group(
        400,
        result_list(85, (5, 13), &[410]),
        &[40],
        40,
    ));
    assert_eq!(apart(&nested), vec![10, 20, 410]);
}

#[test]
fn a_mirror_group_that_contradicts_the_chain_leaves_its_parts_in_the_order() {
    for (results, seeds, previous) in [
        (&[20][..], &[40][..], 40),
        (&[10][..], &[40][..], 10),
        (&[10][..], &[20][..], 40),
        (&[10][..], &[10][..], 40),
        (&[10][..], &[][..], 40),
    ] {
        let mut objects = holes();
        objects.push(plane());
        objects.push(mirror_group(
            400,
            result_list(85, (5, 13), results),
            seeds,
            previous,
        ));
        assert_eq!(ids(&objects), vec![90, 40, 10, 20], "{results:?} {seeds:?}");
    }
    let mut objects = holes();
    objects.push(mirror_group(
        400,
        result_list(85, (5, 13), &[10]),
        &[40],
        40,
    ));
    assert_eq!(ids(&objects), vec![90, 40, 10, 20], "no plane");
}

#[test]
fn mirror_groups_that_share_a_created_part_have_no_place() {
    let mut objects = holes();
    objects.push(plane());
    for id in [400, 401] {
        objects.push(mirror_group(id, result_list(85, (5, 13), &[10]), &[40], 40));
    }
    assert_eq!(ids(&objects), vec![90, 40, 10, 20]);
}

#[test]
fn a_mirror_group_reads_its_plane_and_the_members_of_a_seed_group() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let objects = [
        part(10, "JMHoleFunction", 40),
        part(20, "JMHoleFunction", 10),
        part(40, "JMHoleFunction", 90),
        part(90, "JMProtrusionFunction", 0),
        plane(),
        pattern_group(300, &[40, 10], 90),
        mirror_group(400, result_list(85, (5, 13), &[20]), &[300], 10),
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let file = crate::test_support::document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&CLASSES, &[])),
    ]);
    let result = crate::SolidEdgeCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(400))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected a pattern");
    };
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(members) = &features.picks else {
        panic!("expected named picks");
    };
    let targets: Vec<_> = members.as_slice().iter().map(|pick| &pick.target).collect();
    assert_eq!(
        targets,
        [
            &PickTarget::FeatureResult(feature_id(40)),
            &PickTarget::FeatureResult(feature_id(10))
        ]
    );
    let PatternLayout::Mirror(layout) = &pattern.layout else {
        panic!("expected a mirror layout");
    };
    let plane = layout.plane.resolved.as_ref().unwrap();
    assert!((plane.origin.get().x - 20.0).abs() < 1e-9);
    assert!((plane.normal.as_raw().x - 1.0).abs() < 1e-9);
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.mirror-layout-assumed"));
    let assumed = losses
        .iter()
        .find(|loss| loss.code.local_code() == "feature.chain-assumed")
        .unwrap();
    assert!(assumed
        .message
        .contains("1 mirror group(s) with no carrier"));
    assert!(!assumed.message.contains("have no place"));
}

#[test]
fn a_rollback_to_a_pattern_group_is_after_its_last_member() {
    let mut objects = holes();
    objects.push(pattern_group(300, &[40, 10], 90));
    objects.push(owner(300));
    assert_eq!(order(&objects).1, 10);
}

#[test]
fn two_groups_that_name_one_carrier_leave_the_order_unread() {
    let carried = |id: u32| {
        let mut body = Vec::new();
        put(&mut body, 107 - 8, 20);
        Object {
            id,
            form: 1,
            flags: 0,
            body,
        }
    };
    let objects = [
        part(20, "JMFastPatternFunction", 90),
        part(90, "JMProtrusionFunction", 0),
        carried(300),
        carried(310),
    ];
    assert_eq!(
        read(&objects, chain_order),
        Err("two groups name the same carrier")
    );
}
