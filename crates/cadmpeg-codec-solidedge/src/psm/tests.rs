// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{Cluster, SpaceMap, TypeTable};
use crate::layout::{type_declaration, type_table_section_header};
use crate::test_support::{cluster_and_map, type_table, Object};

fn objects() -> Vec<Object> {
    vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![1; 5],
        },
        Object {
            id: 2,
            form: 1,
            flags: 0x2000,
            body: vec![2; 9],
        },
        Object {
            id: 3,
            form: 7,
            flags: 0,
            body: vec![3; 4],
        },
    ]
}

#[test]
fn map_cluster_and_type_table_resolve_each_object() {
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects());
    let map = SpaceMap::parse(&map_bytes).unwrap();
    assert_eq!(map.items().len(), 3);
    assert_eq!(map.items()[1].id, 2);
    assert_eq!(map.items()[1].flags, 0x2000);
    let maps = [(0, map.clone())];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let all: Vec<_> = cluster.objects().collect();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].bytes.len(), 8 + 5);
    assert_eq!(all[1].bytes.len(), 8 + 9);
    assert_eq!(all[2].bytes.len(), 8 + 4);
    let second = cluster.object(2).unwrap();
    assert_eq!((second.id, second.form, second.flags), (2, 1, 0x2000));
    assert_eq!(&second.bytes[8..], &[2; 9]);
    assert!(cluster.object(99).is_none());
}

#[test]
fn type_table_parses_declarations_and_compact_records() {
    let bytes = type_table(&["Alpha", "Beta"], &[1, 0xFFFF, 0]);
    let table = TypeTable::parse(&bytes).unwrap();
    assert_eq!(table.class_name(0, 0), Some("Beta"));
    assert_eq!(table.class_name(2, 0), Some("Alpha"));
    let empty = TypeTable::parse(&type_table(&[], &[])).unwrap();
    assert_eq!(empty.class_name(0, 0), None);
}

#[test]
fn type_table_accepts_the_declaration_link_word() {
    let mut bytes = type_table(&["Alpha", "Beta"], &[1, 0]);
    // The `u16` at declaration offset 22 does not take part in the class rule.
    bytes[20 + 22..20 + 24].copy_from_slice(&0x000e_u16.to_le_bytes());
    let table = TypeTable::parse(&bytes).unwrap();
    assert_eq!(table.class_name(0, 0), Some("Beta"));
    assert_eq!(table.class_name(1, 0), Some("Alpha"));
}

#[test]
fn type_table_accepts_an_earlier_relation_word() {
    let mut bytes = type_table(&["Alpha", "Beta"], &[]);
    let second = type_table_section_header::LEN
        + type_declaration::LEN
        + b"Alpha\0".len()
        + 2
        + b"x\0".len();
    let word = second + type_declaration::RELATION_WORD;
    bytes[word..word + 2].copy_from_slice(&0_u16.to_le_bytes());
    let table = TypeTable::parse(&bytes).unwrap();
    assert_eq!(table.class_name(0, 0), Some("Alpha"));
    assert_eq!(table.class_name(1, 0), Some("Beta"));
}

#[test]
fn type_table_counts_relation_words_at_or_above_their_own_index() {
    let bytes = type_table(&["Alpha", "Beta"], &[]);
    let second = type_table_section_header::LEN
        + type_declaration::LEN
        + b"Alpha\0".len()
        + 2
        + b"x\0".len();
    for (at, value) in [
        (type_table_section_header::LEN, 0_u16),
        (second, 1),
        (second, 2),
        (second, u16::MAX - 1),
    ] {
        let mut later = bytes.clone();
        let word = at + type_declaration::RELATION_WORD;
        later[word..word + 2].copy_from_slice(&value.to_le_bytes());
        let table = TypeTable::parse(&later).expect("relation word");
        assert_eq!(table.finite_relations(), 1);
        assert_eq!(table.class_name(1, 0), Some("Beta"));
    }
}

#[test]
fn class_rule_has_three_declaration_branches() {
    let names = ["A", "B", "C", "D", "E", "F"];
    let table = TypeTable::parse(&type_table(&names, &[2, 0xFFFF, 1])).unwrap();
    // A compact record links the form to its declaration.
    assert_eq!(table.class_name(0, 0), Some("C"));
    assert_eq!(table.class_name(2, 0), Some("B"));
    // A compact value of 0xFFFF names declaration `f` itself.
    assert_eq!(table.class_name(1, 0), Some("B"));
    // A form at or above the compact count names declaration `f`.
    assert_eq!(table.class_name(5, 0), Some("F"));
    // Bit 0x2000 of the flags names declaration `f` despite the link.
    assert_eq!(table.class_name(0, 0x2000), Some("A"));
    assert_eq!(table.class_name(0, 0x2001), Some("A"));
    // A declaration that does not exist has no class.
    assert_eq!(table.class_name(9, 0), None);
    assert_eq!(table.class_name(0, 0x4000), Some("C"));
}

#[test]
fn space_map_rejects_what_does_not_walk() {
    let (_, map) = cluster_and_map(&objects());
    assert!(SpaceMap::parse(&map).is_some());
    let mut bad_magic = map.clone();
    bad_magic[0] = b'x';
    assert!(SpaceMap::parse(&bad_magic).is_none());
    let mut trailing = map.clone();
    trailing.push(0);
    assert!(SpaceMap::parse(&trailing).is_none());
    let mut inflated = map.clone();
    inflated[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(SpaceMap::parse(&inflated).is_none());
    let mut short_item = map.clone();
    short_item[12..14].copy_from_slice(&4_u16.to_le_bytes());
    assert!(SpaceMap::parse(&short_item).is_none());
    let mut free_list = map.clone();
    free_list[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(SpaceMap::parse(&free_list).is_none());
    // No prefix of the stream other than the whole of it parses, and none
    // panics.
    for len in 0..map.len() {
        assert!(SpaceMap::parse(&map[..len]).is_none());
    }
}

#[test]
fn space_map_skips_the_free_list_and_item_bodies() {
    let (_, plain) = cluster_and_map(&objects());
    // Two free serials follow the header; the first item gains a 3-byte body.
    let mut map = plain[..12].to_vec();
    map[10..12].copy_from_slice(&2_u16.to_le_bytes());
    map.extend_from_slice(&[9, 0, 8, 0]);
    let mut items = plain[12..].to_vec();
    items[0..2].copy_from_slice(&19_u16.to_le_bytes());
    items.splice(18..18, [7, 7, 7]);
    map.extend_from_slice(&items);
    let parsed = SpaceMap::parse(&map).unwrap();
    assert_eq!(parsed.items().len(), 3);
    assert_eq!(parsed.items()[2].id, 3);
}

#[test]
fn cluster_must_match_its_map_and_a_bad_frame_loses_only_its_object() {
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects());
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map.clone())];
    let mut wrong_count = cluster_bytes.clone();
    wrong_count[4] = 9;
    assert!(Cluster::parse_many(&wrong_count, &maps).is_none());
    let mut wrong_magic = cluster_bytes.clone();
    wrong_magic[0] ^= 1;
    assert!(Cluster::parse_many(&wrong_magic, &maps).is_none());
    // The second object's frame carries another identifier.
    let second = map.items()[1].offset;
    let mut damaged = cluster_bytes.clone();
    damaged[second + 4] ^= 0xff;
    let cluster = Cluster::parse_many(&damaged, &maps).unwrap();
    assert!(cluster.object(2).is_none());
    assert_eq!(cluster.objects().count(), 2);
    assert!(cluster.object(3).is_some());
    // A truncated stream loses the objects past the cut.
    let cut = Cluster::parse_many(&cluster_bytes[..second + 3], &maps).unwrap();
    assert_eq!(cut.objects().count(), 1);
}

#[test]
fn type_table_rejects_what_does_not_walk() {
    let bytes = type_table(&["Alpha", "Beta"], &[1, 0]);
    assert!(TypeTable::parse(&bytes).is_some());
    for len in 0..bytes.len() {
        assert!(TypeTable::parse(&bytes[..len]).is_none(), "prefix {len}");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(TypeTable::parse(&trailing).is_none());
    let mut bad_index = bytes.clone();
    bad_index[20 + 16] = 5;
    assert!(TypeTable::parse(&bad_index).is_none());
    let mut unequal = bytes.clone();
    unequal[14] = 9;
    assert!(TypeTable::parse(&unequal).is_none());
    let mut huge = bytes.clone();
    huge[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
    huge[14..16].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(TypeTable::parse(&huge).is_none());
    let mut no_terminator = bytes.clone();
    // The first name ends at declaration offset 30 + 6.
    no_terminator[20 + 30 + 5] = b'!';
    assert!(TypeTable::parse(&no_terminator).is_none());
}

#[test]
fn paired_declaration_words_preserve_all_class_routes() {
    use crate::test_support::type_table_with_declaration_words;

    for words in [[0xffff, 0xffff, 0xffff], [0xffff, 0x000e, 0x000e]] {
        let bytes =
            type_table_with_declaration_words(&["Alpha", "Beta", "Gamma"], &[2, 0xffff], &words);
        let table = TypeTable::parse(&bytes).unwrap();
        assert_eq!(table.class_name(0, 0), Some("Gamma"));
        assert_eq!(table.class_name(0, 0x2000), Some("Alpha"));
        assert_eq!(table.class_name(1, 0), Some("Beta"));
        assert_eq!(table.class_name(2, 0), Some("Gamma"));
    }
}

#[test]
fn finite_declaration_relation_preserves_suffix_and_compact_links() {
    let mut bytes = type_table(&["Alpha", "Beta"], &[1, 0]);
    bytes[42..44].copy_from_slice(&7_u16.to_le_bytes());
    let table = TypeTable::parse(&bytes).expect("finite relation declaration");
    assert_eq!(table.finite_relations(), 1);
    assert_eq!(table.class_name(0, 0), Some("Beta"));
    assert_eq!(table.class_name(1, 0), Some("Alpha"));
    bytes.push(0);
    assert!(TypeTable::parse(&bytes).is_none());
}

#[test]
fn a_free_serial_of_another_cluster_is_not_a_deleted_object() {
    let objects = [
        Object {
            id: 200,
            form: 8,
            flags: 0,
            body: vec![],
        },
        Object {
            id: 201,
            form: u16::MAX,
            flags: 0,
            body: vec![],
        },
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    assert!(cluster.is_freed(201));
    assert!(!cluster.is_freed(0x2000 + 201));
    assert!(!cluster.is_freed(200));
}

#[test]
fn older_feature_classes_use_canonical_names() {
    let names = [
        "PartObject",
        "GrouFeatureObject",
        "JMPartOwner",
        "ProfileSet Object",
        "Profile Object",
        "ReferencePlaneObject",
        "JMPartReference Object",
        "Pattern Profile Object",
        "Profile2d Object",
        "Line Object",
        "Circle Object",
        "Arc Object",
        "Hole2d Object",
        "ReferenceAxisObject",
        "Rectangular Pattern Object",
        "JDim Object",
        "Hole Data Holder",
        "TopologyProxyObject",
        "Construction object",
    ];
    let expected = [
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "CLSID_JMPartOwner",
        "CLSID_JProfileSet",
        "CLSID_JProfile",
        "ReferencePlaneObject",
        "CLSID_JMPartReference",
        "CLSID_JPatternProfile",
        "CLSID_JProfile2d",
        "CLSID_JLine2d",
        "CLSID_JCircle2d",
        "CLSID_JArc2d",
        "CLSID_JHole2d",
        "CLSID_JMRefAxis",
        "CLSID_JPattern2d",
        "CLSID_JDim",
        "CLSID_JMHolePropData",
        "CLSID_JMTopologyProxy",
        "CLSID_JMConstruction",
    ];
    let table = TypeTable::parse(&type_table(&names, &[])).unwrap();
    for (index, name) in expected.iter().enumerate() {
        assert_eq!(
            table.class_name(u16::try_from(index).unwrap(), 0),
            Some(*name)
        );
    }
}

fn cluster_table_bytes(entries: &[(u8, u16, &[u32], &str)], marker: u32) -> Vec<u8> {
    let mut out = b"clst".to_vec();
    out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&marker.to_le_bytes());
    for &(flag, index, cids, name) in entries {
        let mut utf16: Vec<u16> = name.encode_utf16().collect();
        utf16.push(0);
        let name_len = u32::try_from(utf16.len() * 2).unwrap();
        out.extend_from_slice(&name_len.to_le_bytes());
        out.push(flag);
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&u32::try_from(cids.len()).unwrap().to_le_bytes());
        for &cid in cids {
            out.extend_from_slice(&cid.to_le_bytes());
        }
        for unit in utf16 {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    }
    out
}

fn space_map_bytes(items: &[(usize, u32, u16, u16)], free: &[u16]) -> Vec<u8> {
    let mut out = b"sseg".to_vec();
    out.extend_from_slice(&u16::try_from(items.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&u16::try_from(free.len()).unwrap().to_le_bytes());
    for &serial in free {
        out.extend_from_slice(&serial.to_le_bytes());
    }
    for &(offset, id, form, flags) in items {
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(form << 6).to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
    }
    out
}

#[test]
fn cluster_table_lists_assigned_clusters_and_rejects_malformed_tables() {
    let valid = cluster_table_bytes(
        &[
            (1, 0, &[0, 3, 4], "PSMcluster0"),
            (1, 1, &[1], "Dynamic Attributes Metadata"),
            (1, 2, &[2], "Unclustered Dynamic Attributes"),
        ],
        16,
    );
    assert_eq!(super::cluster_zero_ids(&valid), Some(vec![0, 3, 4]));
    assert_eq!(
        super::space_map_stream(0).as_deref(),
        Some("PSMspacemap/0x00000000")
    );
    assert_eq!(
        super::space_map_stream(3).as_deref(),
        Some("PSMspacemap/0x00006000")
    );
    assert_eq!(
        super::space_map_stream((1 << 19) - 1).as_deref(),
        Some("PSMspacemap/0xffffe000")
    );
    assert_eq!(super::space_map_stream(1 << 19), None);
    assert_eq!(super::space_map_stream(u32::MAX), None);

    let mut bad_magic = valid.clone();
    bad_magic[0] = b'x';
    assert!(super::cluster_zero_ids(&bad_magic).is_none());
    let mut trailing = valid.clone();
    trailing.push(0);
    assert!(super::cluster_zero_ids(&trailing).is_none());
    for len in 0..valid.len() {
        assert!(super::cluster_zero_ids(&valid[..len]).is_none());
    }
    let bad_marker = cluster_table_bytes(&[(1, 0, &[0], "PSMcluster0")], 15);
    assert!(super::cluster_zero_ids(&bad_marker).is_none());
    let bad_flag = cluster_table_bytes(&[(2, 0, &[0], "PSMcluster0")], 16);
    assert!(super::cluster_zero_ids(&bad_flag).is_none());
    let bad_index = cluster_table_bytes(&[(1, 1, &[0], "PSMcluster0")], 16);
    assert!(super::cluster_zero_ids(&bad_index).is_none());
    let dup_cid = cluster_table_bytes(&[(1, 0, &[0, 0], "PSMcluster0")], 16);
    assert!(super::cluster_zero_ids(&dup_cid).is_none());
    let empty_cids = cluster_table_bytes(&[(1, 0, &[], "PSMcluster0")], 16);
    assert!(super::cluster_zero_ids(&empty_cids).is_none());
    let missing_c0 = cluster_table_bytes(&[(1, 0, &[1], "Other")], 16);
    assert!(super::cluster_zero_ids(&missing_c0).is_none());
    let interior_nul = cluster_table_bytes(&[(1, 0, &[0], "PSM\0cluster0")], 16);
    assert!(super::cluster_zero_ids(&interior_nul).is_none());
}

#[test]
fn cluster_parse_many_spans_multiple_space_maps_and_tracks_free_lists() {
    let id_c0_a = 1_u32;
    let id_c0_b = 2_u32;
    let id_c3 = (3_u32 << 13) | 5;
    let mut bytes = 0x6c90_f544_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    let off_a = bytes.len();
    bytes.extend_from_slice(&0x5151_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&id_c0_a.to_le_bytes());
    bytes.extend_from_slice(&[0xaa; 4]);
    let off_b = bytes.len();
    bytes.extend_from_slice(&0x5151_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&id_c0_b.to_le_bytes());
    bytes.extend_from_slice(&[0xbb; 6]);
    let off_c3 = bytes.len();
    bytes.extend_from_slice(&0x5151_u16.to_le_bytes());
    bytes.extend_from_slice(&3_u16.to_le_bytes());
    bytes.extend_from_slice(&id_c3.to_le_bytes());
    bytes.extend_from_slice(&[0xcc; 5]);

    let map0 = SpaceMap::parse(&space_map_bytes(
        &[(off_a, id_c0_a, 1, 0), (off_b, id_c0_b, 2, 0)],
        &[9],
    ))
    .unwrap();
    let map3 = SpaceMap::parse(&space_map_bytes(&[(off_c3, id_c3, 3, 0)], &[7])).unwrap();
    assert!(Cluster::parse_many(&bytes, &[(0, map0.clone())]).is_none());

    let maps = vec![(0, map0.clone()), (3, map3.clone())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let ids: Vec<u32> = cluster.objects().map(|obj| obj.id).collect();
    assert_eq!(ids, vec![id_c0_a, id_c0_b, id_c3]);
    assert_eq!(&cluster.object(id_c3).unwrap().bytes[8..], &[0xcc; 5]);
    assert!(cluster.is_freed(9));
    assert!(cluster.is_freed((3 << 13) | 7));
    assert!(!cluster.is_freed(7));
    assert!(!cluster.is_freed((1 << 13) | 9));

    let dup_cluster = vec![(0, map0.clone()), (0, map0.clone())];
    assert!(Cluster::parse_many(&bytes, &dup_cluster).is_none());
    let mut bad_count = bytes.clone();
    bad_count[4..8].copy_from_slice(&2_u32.to_le_bytes());
    assert!(Cluster::parse_many(&bad_count, &maps).is_none());
    let dup_off_map = SpaceMap::parse(&space_map_bytes(&[(off_b, id_c3, 3, 0)], &[])).unwrap();
    assert!(Cluster::parse_many(&bytes, &[(0, map0), (3, dup_off_map)]).is_none());
}

#[test]
fn cluster_zero_with_other_cluster_bits_keeps_cluster_and_refuses_duplicate_ids() {
    use crate::test_support::{
        cluster_table, decode, document, navigator_body, part_body, Object as TestObject,
    };

    let objects = [
        TestObject {
            id: 10,
            form: 0,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        TestObject {
            id: 5000,
            form: 1,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10]),
        },
        TestObject {
            id: 1,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
        TestObject {
            id: 2,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
        TestObject {
            id: 3,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
        TestObject {
            id: 99,
            form: 2,
            flags: 0,
            body: vec![0; 8],
        },
    ];
    let (mut cluster, mut map) = cluster_and_map(&objects);
    let stride = 18_usize;
    let other_id = (1_u32 << 13) | 0x63;
    for i in 0..objects.len() {
        let base = 12 + i * stride;
        let id = u32::from_le_bytes(map[base + 6..base + 10].try_into().unwrap());
        if id == 99 {
            map[base + 6..base + 10].copy_from_slice(&other_id.to_le_bytes());
            let off = usize::try_from(u32::from_le_bytes(
                map[base + 2..base + 6].try_into().unwrap(),
            ))
            .unwrap();
            cluster[off + 4..off + 8].copy_from_slice(&other_id.to_le_bytes());
        }
    }
    let parsed_map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, parsed_map)];
    let parsed_cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    assert!(parsed_cluster.object(other_id).is_some());

    let types = type_table(
        &[
            "CLSID_JMPart",
            "CLSID_JMFeatureNavigator",
            "ReferencePlaneObject",
        ],
        &[],
    );
    let ok = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", types.clone()),
    ]));
    assert_eq!(ok.ir().design.features.len(), 1);
    assert!(!ok
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"));

    let (mut dup_cluster, mut dup_map) = cluster_and_map(&objects);
    let first = 12 + 2 * stride;
    let second = 12 + 3 * stride;
    let id_a = u32::from_le_bytes(dup_map[first + 6..first + 10].try_into().unwrap());
    dup_map[second + 6..second + 10].copy_from_slice(&id_a.to_le_bytes());
    let off = usize::try_from(u32::from_le_bytes(
        dup_map[second + 2..second + 6].try_into().unwrap(),
    ))
    .unwrap();
    dup_cluster[off + 4..off + 8].copy_from_slice(&id_a.to_le_bytes());
    let dup = decode(document(&[
        ("PSMcluster0", dup_cluster),
        ("PSMspacemap/0x00000000", dup_map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", types),
    ]));
    assert!(dup.ir().design.features.is_empty());
    assert!(dup
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"));
}
