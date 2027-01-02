// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{Cluster, SpaceMap, TypeTable};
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
fn class_rule_has_three_declaration_branches() {
    let names = ["A", "B", "C", "D", "E", "F"];
    let table = TypeTable::parse(&type_table(&names, &[2, 0xFFFF, 1])).unwrap();
    assert_eq!(table.class_name(0, 0), Some("C"));
    assert_eq!(table.class_name(2, 0), Some("B"));
    assert_eq!(table.class_name(1, 0), Some("B"));
    assert_eq!(table.class_name(5, 0), Some("F"));
    assert_eq!(table.class_name(0, 0x2000), Some("A"));
    assert_eq!(table.class_name(0, 0x2001), Some("A"));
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
    for len in 0..map.len() {
        assert!(SpaceMap::parse(&map[..len]).is_none());
    }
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
    let second = map.items()[1].offset;
    let mut damaged = cluster_bytes.clone();
    damaged[second + 4] ^= 0xff;
    let cluster = Cluster::parse_many(&damaged, &maps).unwrap();
    assert!(cluster.object(2).is_none());
    assert_eq!(cluster.objects().count(), 2);
    assert!(cluster.object(3).is_some());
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
    no_terminator[20 + 30 + 5] = b'!';
    assert!(TypeTable::parse(&no_terminator).is_none());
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
        "Point Object",
        "BspCurve Object",
        "ReferenceAxisObject",
        "Rectangular Pattern Object",
        "JDim Object",
        "Hole Data Holder",
        "TopologyProxyObject",
        "Construction object",
        "linear key-point extent Object",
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
        "CLSID_JPoint2d",
        "CLSID_JBspCurve2d",
        "CLSID_JMRefAxis",
        "CLSID_JPattern2d",
        "CLSID_JDim",
        "CLSID_JMHolePropData",
        "CLSID_JMTopologyProxy",
        "CLSID_JMConstruction",
        "CLSID_JMKeyPointExtent",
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

mod work_limit {
    use super::super::*;
    use crate::test_support::{cluster_and_map, Object};

    #[test]
    fn shared_record_reads_charge_one_budget_and_report_one_loss() {
        let (bytes, map) = cluster_and_map(&[Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 16],
        }]);
        let maps = [(0, SpaceMap::parse(&map).unwrap())];
        let cluster = Cluster::parse_with_work(&bytes, &maps, 24).unwrap();
        let object = cluster.object(1).unwrap();
        assert!(cluster.charge_scan(&object).is_ok());
        let mut losses = Vec::new();
        cluster.state_losses(&mut losses);
        assert!(losses.is_empty());
        let shared = cluster.clone();
        assert!(shared.charge_scan(&object).is_err());
        assert!(cluster.reads_exhausted());
        assert_eq!(cluster.object(1), Some(object));
        cluster.state_losses(&mut losses);
        cluster.state_losses(&mut losses);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SolidEdgeLossCode::ObjectReadsCapped.note("").code
        );
    }
}
