// SPDX-License-Identifier: Apache-2.0
use cadmpeg_parasolid::deltas::replay::history::PartitionHistory;
use cadmpeg_parasolid::records::node_type::{FACE, GROUP};
use cadmpeg_parasolid::records::{DeltasRecords, PrimaryRecords};
use cadmpeg_parasolid::test_support::replay::{embedded_partition, DeltasStream, Mark, TestNode};

use super::*;
use crate::native::parasolid::group_member::{GroupMemberTarget, GroupNodeFamily};

const MEMBER: u16 = 91;
const PLANE: u16 = 50;
const FACE_XMT: u32 = 20;
const SURFACE: u32 = 21;

#[derive(Clone, Copy)]
struct Held {
    group: u32,
    created: usize,
    member: usize,
}

const fn held(group: u32, created: usize, member: usize) -> Held {
    Held {
        group,
        created,
        member,
    }
}

const fn list_record(group: u32) -> u32 {
    group + 100
}

fn history(face: usize, surface: usize, groups: &[Held]) -> PartitionHistory {
    let last = groups
        .iter()
        .flat_map(|held| [held.created, held.member])
        .chain([face, surface])
        .max()
        .unwrap();
    let mark = |change: usize| Mark {
        xmt: 200 + u32::try_from(change).unwrap(),
        preceding: if change == 0 {
            1
        } else {
            199 + u32::try_from(change).unwrap()
        },
        identifier: 1 + u32::try_from(change).unwrap(),
    };
    let mut nodes = vec![
        TestNode::face(FACE_XMT, SURFACE),
        TestNode::bare(PLANE, SURFACE),
    ];
    for held in groups {
        nodes.push(TestNode::group(held.group, 1));
        nodes.push(TestNode::member(
            list_record(held.group),
            held.group,
            FACE_XMT,
        ));
    }
    let mut stream = DeltasStream::embedded(mark(last));
    for change in (1..=last).rev() {
        let mut created = Vec::new();
        if face == change {
            created.push((FACE_XMT, FACE));
        }
        if surface == change {
            created.push((SURFACE, PLANE));
        }
        for held in groups {
            if held.created == change {
                created.push((held.group, GROUP));
            }
            if held.member == change {
                created.push((list_record(held.group), MEMBER));
            }
        }
        stream = stream.delta(&[], &created, &[]).marks(&[mark(change - 1)]);
    }
    let deltas = stream.terminator().finish();
    let bytes = embedded_partition(&nodes);
    let primary = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let records = DeltasRecords::read(&deltas).unwrap();
    PartitionHistory::read(&primary, &records).unwrap()
}

fn feature(key: &str) -> FeatureId {
    FeatureId::mint(format!("nx:feature-history:feature#{key}")).unwrap()
}

fn writer(key: &str, family: WriterFamily) -> Writer {
    Writer {
        feature: feature(key),
        family,
    }
}

fn birth(history: &PartitionHistory) -> Option<Birth> {
    Some(Birth {
        entity: history.created(FACE_XMT)?,
        surface: history.surface_created(FACE_XMT),
    })
}

fn member(group: u32) -> ParasolidGroupMember {
    ParasolidGroupMember {
        id: format!("nx:s0:parasolid-group-member#{group}"),
        primary_stream_ordinal: 0,
        group_xmt: group,
        group_node_id: group,
        ordinal: 0,
        list_record_xmt: list_record(group),
        member_xmt: FACE_XMT,
        target: GroupMemberTarget {
            family: GroupNodeFamily::Face,
            node_id: 7,
            current_xmt: Some(FACE_XMT),
        },
    }
}

fn lineage(face: usize, surface: usize, groups: &[Held]) -> Option<EntityLineage> {
    lineage_of(face, surface, groups, |_| WriterFamily::Other)
}

fn lineage_of(
    face: usize,
    surface: usize,
    groups: &[Held],
    family: impl Fn(u32) -> WriterFamily,
) -> Option<EntityLineage> {
    let history = history(face, surface, groups);
    Claims {
        birth: birth(&history),
        claims: groups
            .iter()
            .map(|held| {
                Claim::of(
                    &history,
                    &member(held.group),
                    &writer(&held.group.to_string(), family(held.group)),
                )
            })
            .collect(),
    }
    .lineage()
}

fn expected(maker: u32, modifiers: &[u32], collectors: &[u32]) -> EntityLineage {
    let feature = |group: &u32| feature(&group.to_string());
    EntityLineage {
        maker: feature(&maker),
        modifiers: modifiers.iter().map(feature).collect(),
        collectors: collectors.iter().map(feature).collect(),
    }
}

#[test]
fn later_groups_modify_the_entity_in_main_line_order() {
    let groups = [held(12, 4, 4), held(11, 3, 3), held(10, 1, 1)];
    assert_eq!(lineage(1, 1, &groups), Some(expected(10, &[11, 12], &[])));
}

#[test]
fn an_older_group_collects_an_entity_on_a_new_surface() {
    let groups = [held(10, 1, 2), held(11, 2, 2)];
    assert_eq!(lineage(2, 2, &groups), Some(expected(11, &[], &[10])));
}

#[test]
fn an_older_group_does_not_collect_a_face_on_an_older_surface() {
    let groups = [held(10, 1, 2), held(11, 2, 2)];
    assert_eq!(lineage(2, 1, &groups), None);
}

#[test]
fn groups_of_one_change_have_no_order() {
    assert_eq!(lineage(1, 1, &[held(10, 1, 1), held(11, 1, 1)]), None);
    let later = [held(10, 1, 1), held(11, 2, 2), held(12, 2, 2)];
    assert_eq!(lineage(1, 1, &later), None);
}

fn package_10(group: u32) -> WriterFamily {
    if group == 10 {
        WriterFamily::HolePackage
    } else {
        WriterFamily::Hole
    }
}

#[test]
fn a_hole_package_collects_what_its_hole_operation_makes_in_one_change() {
    let made = [held(10, 1, 1), held(11, 1, 1)];
    assert_eq!(
        lineage_of(1, 1, &made, package_10),
        Some(expected(11, &[], &[10]))
    );
    let modified = [held(12, 1, 1), held(10, 2, 2), held(11, 2, 2)];
    assert_eq!(
        lineage_of(1, 1, &modified, package_10),
        Some(expected(12, &[11], &[10]))
    );
    let two_holes = [held(10, 1, 1), held(11, 1, 1), held(12, 1, 1)];
    assert_eq!(lineage_of(1, 1, &two_holes, package_10), None);
}

#[test]
fn an_entity_older_than_each_of_its_groups_has_no_maker() {
    assert_eq!(lineage(1, 1, &[held(10, 2, 2), held(11, 3, 3)]), None);
}

#[test]
fn a_membership_later_than_its_group_and_entity_states_no_part() {
    assert_eq!(lineage(1, 1, &[held(10, 1, 1), held(11, 2, 3)]), None);
    assert_eq!(lineage(1, 1, &[held(10, 1, 3), held(11, 2, 2)]), None);
}

fn group_use(write: &str, group: u32) -> FeatureBodyWriteGroupPartitionUse {
    FeatureBodyWriteGroupPartitionUse {
        id: format!("{write}-use"),
        body_write: write.to_owned(),
        body_identity: 1,
        group_node: group,
        partition_stream_ordinal: 0,
        parasolid_group_records: Vec::new(),
        parasolid_group_members: vec![member(group).id],
    }
}

fn written(
    writes: &[(&str, u32, Option<&str>)],
    lines: &MainLines,
) -> BTreeMap<String, EntityLineage> {
    let uses = writes
        .iter()
        .map(|(write, group, _)| group_use(write, *group))
        .collect::<Vec<_>>();
    let writers = writes
        .iter()
        .filter_map(|(write, _, key)| Some((*write, writer((*key)?, WriterFamily::Other))))
        .collect();
    let records = [member(10), member(11)];
    let members = records
        .iter()
        .map(|member| (member.id.as_str(), Some(member)))
        .collect();
    lineages(&uses, &writers, &members, lines)
}

#[test]
fn a_group_states_a_feature_only_where_one_feature_names_it() {
    let groups = [held(10, 1, 1), held(11, 2, 2)];
    let lines = MainLines::of_partition(0, history(1, 1, &groups));
    let named = written(&[("a", 10, Some("a")), ("b", 11, Some("b"))], &lines);
    assert_eq!(
        named,
        BTreeMap::from([(
            format!("nx:s0:face#{FACE_XMT}"),
            EntityLineage {
                maker: feature("a"),
                modifiers: vec![feature("b")],
                collectors: BTreeSet::new(),
            }
        )])
    );
    let one = ("a", 10, Some("a"));
    let shared = [one, ("b", 11, Some("b")), ("c", 11, Some("c"))];
    assert!(written(&shared, &lines).is_empty());
    assert!(written(&[one, ("b", 11, None)], &lines).is_empty());
    let twice = [one, ("b", 11, Some("b")), ("c", 11, Some("b"))];
    assert_eq!(written(&twice, &lines), named);
}
