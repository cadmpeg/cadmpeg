// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::selection::Picks;

use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{cluster_and_map, type_table, Object};

fn double_body(value: f64) -> Vec<u8> {
    value.to_le_bytes().to_vec()
}

fn whole_body_proxy(extended: bool, key: u32, face_count: u32) -> Vec<u8> {
    let mut raw = [0_u8; 44];
    let flags: u32 = if extended { 0x8002_0001 } else { 0x0002_0001 };
    raw[8..12].copy_from_slice(&flags.to_le_bytes());
    let shift = if extended { 4 } else { 0 };
    raw[16 + shift] = 0xC8;
    raw[17 + shift] = 15;
    raw[21 + shift..25 + shift].copy_from_slice(&key.to_le_bytes());
    raw[30 + shift..34 + shift].copy_from_slice(&face_count.to_le_bytes());
    raw[8..].to_vec()
}

fn boolean_part_body(
    target_id: u32,
    tools: &[(u32, u32)],
    op_id: u32,
    opt1_id: u32,
    opt2_id: u32,
) -> (Vec<u8>, usize) {
    let end = 214usize;
    let tail_at = end + 104 + tools.len() * 40;
    let mut raw = vec![0_u8; tail_at + 96];
    let write_list = |buf: &mut [u8], at: usize, count: u32| {
        buf[at..at + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
        buf[at + 4..at + 8].copy_from_slice(&count.to_le_bytes());
        buf[at + 8..at + 12].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    };
    write_list(&mut raw, end + 60, 1);
    raw[end + 72..end + 76].copy_from_slice(&target_id.to_le_bytes());
    write_list(&mut raw, end + 92, u32::try_from(tools.len() * 2).unwrap());
    for (i, &(proxy_id, flag_id)) in tools.iter().enumerate() {
        let pair_at = end + 104 + i * 40;
        raw[pair_at..pair_at + 4].copy_from_slice(&proxy_id.to_le_bytes());
        raw[pair_at + 20..pair_at + 24].copy_from_slice(&flag_id.to_le_bytes());
    }
    for (i, id) in [op_id, opt1_id, opt2_id].into_iter().enumerate() {
        let at = tail_at + i * 28;
        raw[at..at + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        raw[at + 4..at + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        raw[at + 8..at + 12].copy_from_slice(&id.to_le_bytes());
    }
    (raw[8..].to_vec(), end)
}

fn with_cluster<T>(
    objects: &[Object],
    classes: &[&str],
    run: impl FnOnce(&Cluster<'_>, &TypeTable) -> T,
) -> T {
    let (cluster_bytes, map_bytes) = cluster_and_map(objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(classes, &[])).unwrap();
    run(&cluster, &types)
}

fn pick_keys(picks: &Picks<cadmpeg_ir::design::selection::Ordered>) -> Vec<i64> {
    let Picks::Named(members) = picks else {
        panic!("expected named picks, got {picks:?}");
    };
    members
        .as_slice()
        .iter()
        .map(|p| match &p.native.as_ref().unwrap().value {
            NativeNameValue::Integers(vals) => vals[0],
            other => panic!("expected integers, got {other:?}"),
        })
        .collect()
}

#[test]
fn decodes_subtract_join_intersect_with_standard_and_extended_body_proxies() {
    let classes = [
        "CLSID_JMPart",
        "CLSID_JMTopologyProxy",
        "Double Value Object",
    ];
    for (op_code, expected_op, extended) in [
        (130.0, BooleanOp::Cut, true),
        (131.0, BooleanOp::Join, false),
        (132.0, BooleanOp::Intersect, true),
    ] {
        let (part_body, end) = boolean_part_body(10, &[(11, 20), (12, 21)], 22, 23, 24);
        let objects = [
            Object {
                id: 1,
                form: 0,
                flags: 0x2000,
                body: part_body,
            },
            Object {
                id: 10,
                form: 1,
                flags: 0x2000,
                body: whole_body_proxy(extended, 0x85, 0),
            },
            Object {
                id: 11,
                form: 1,
                flags: 0x2000,
                body: whole_body_proxy(extended, 0x8d, 0),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0x2000,
                body: whole_body_proxy(!extended, 0x8f, 0),
            },
            Object {
                id: 20,
                form: 2,
                flags: 0x2000,
                body: double_body(44.0),
            },
            Object {
                id: 21,
                form: 2,
                flags: 0x2000,
                body: double_body(44.0),
            },
            Object {
                id: 22,
                form: 2,
                flags: 0x2000,
                body: double_body(op_code),
            },
            Object {
                id: 23,
                form: 2,
                flags: 0x2000,
                body: double_body(1.0),
            },
            Object {
                id: 24,
                form: 2,
                flags: 0x2000,
                body: double_body(1.0),
            },
        ];
        with_cluster(&objects, &classes, |cluster, types| {
            let object = cluster.object(1).unwrap();
            let combine = super::decode_combine(cluster, types, &object, end).unwrap();
            assert_eq!(combine.op, Some(expected_op));
            assert_eq!(pick_keys(&combine.tools.picks), vec![0x8d, 0x8f]);
            let target = combine.target.as_ref().unwrap();
            let Picks::Named(target_members) = &target.picks else {
                panic!("expected named target pick");
            };
            assert_eq!(
                target_members
                    .as_slice()
                    .iter()
                    .next()
                    .unwrap()
                    .native
                    .as_ref()
                    .unwrap()
                    .value,
                NativeNameValue::Integers(vec![0x85])
            );
            assert!(combine.tools_after.is_none());
            for key in ["boolean_tool_flag", "boolean_option_1", "boolean_option_2"] {
                assert!(combine.native_options.contains_key(
                    &CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key).unwrap()
                ));
            }
            let op = FeatureOperation::Combine(Box::new(combine));
            assert!(matches!(op, FeatureOperation::Combine(_)));
        });
    }
}

#[test]
fn rejects_unknown_op_code_non_body_proxy_and_repeated_tool() {
    let classes = [
        "CLSID_JMPart",
        "CLSID_JMTopologyProxy",
        "Double Value Object",
    ];
    let base_objects = |op_code: f64, face_count: u32, tools: &[(u32, u32)]| {
        let (part_body, end) = boolean_part_body(10, tools, 22, 23, 24);
        (
            vec![
                Object {
                    id: 1,
                    form: 0,
                    flags: 0x2000,
                    body: part_body,
                },
                Object {
                    id: 10,
                    form: 1,
                    flags: 0x2000,
                    body: whole_body_proxy(false, 1, 0),
                },
                Object {
                    id: 11,
                    form: 1,
                    flags: 0x2000,
                    body: whole_body_proxy(false, 2, face_count),
                },
                Object {
                    id: 20,
                    form: 2,
                    flags: 0x2000,
                    body: double_body(44.0),
                },
                Object {
                    id: 22,
                    form: 2,
                    flags: 0x2000,
                    body: double_body(op_code),
                },
                Object {
                    id: 23,
                    form: 2,
                    flags: 0x2000,
                    body: double_body(1.0),
                },
                Object {
                    id: 24,
                    form: 2,
                    flags: 0x2000,
                    body: double_body(1.0),
                },
            ],
            end,
        )
    };

    for (op_code, face_count, tools) in [
        (133.0, 0, vec![(11, 20)]),
        (131.0, 1, vec![(11, 20)]),
        (131.0, 0, vec![(11, 20), (11, 20)]),
    ] {
        let (objects, end) = base_objects(op_code, face_count, &tools);
        with_cluster(&objects, &classes, |cluster, types| {
            let object = cluster.object(1).unwrap();
            assert!(super::decode_combine(cluster, types, &object, end).is_err());
        });
    }
}

#[test]
fn retains_indexed_tool_flags_when_non_uniform() {
    let classes = [
        "CLSID_JMPart",
        "CLSID_JMTopologyProxy",
        "Double Value Object",
    ];
    let (part_body, end) = boolean_part_body(10, &[(11, 20), (12, 21)], 22, 23, 24);
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0x2000,
            body: part_body,
        },
        Object {
            id: 10,
            form: 1,
            flags: 0x2000,
            body: whole_body_proxy(false, 1, 0),
        },
        Object {
            id: 11,
            form: 1,
            flags: 0x2000,
            body: whole_body_proxy(false, 2, 0),
        },
        Object {
            id: 12,
            form: 1,
            flags: 0x2000,
            body: whole_body_proxy(false, 3, 0),
        },
        Object {
            id: 20,
            form: 2,
            flags: 0x2000,
            body: double_body(44.0),
        },
        Object {
            id: 21,
            form: 2,
            flags: 0x2000,
            body: double_body(45.0),
        },
        Object {
            id: 22,
            form: 2,
            flags: 0x2000,
            body: double_body(131.0),
        },
        Object {
            id: 23,
            form: 2,
            flags: 0x2000,
            body: double_body(1.0),
        },
        Object {
            id: 24,
            form: 2,
            flags: 0x2000,
            body: double_body(2.0),
        },
    ];
    with_cluster(&objects, &classes, |cluster, types| {
        let object = cluster.object(1).unwrap();
        let combine = super::decode_combine(cluster, types, &object, end).unwrap();
        let edge = |key: &str| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), key).unwrap();
        assert!(!combine
            .native_options
            .contains_key(&edge("boolean_tool_flag")));
        assert!(combine
            .native_options
            .contains_key(&edge("boolean_tool_flag_0")));
        assert!(combine
            .native_options
            .contains_key(&edge("boolean_tool_flag_1")));
    });
}
