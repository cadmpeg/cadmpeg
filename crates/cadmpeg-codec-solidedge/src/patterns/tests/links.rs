// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::*;

fn project_links(
    classes: &[&str],
    objects: &[crate::test_support::Object],
    listed: &[crate::feature_list::Listed],
) -> crate::face_names::ProducerLinks {
    project_with_losses(classes, objects, listed).1
}

fn pattern_profile_directed(
    count: u32,
    step: f64,
    direction: u8,
) -> Vec<crate::test_support::Object> {
    use crate::test_support::Member2d;
    pattern_profile_objects(
        &[
            Member2d::Constraint,
            Member2d::DirectedArc([0.020, 0.015, 0.01, 0.0, TAU], direction),
        ],
        &[201],
        2,
        count,
        step,
    )
}

fn linear_pattern_profile_for_doc(count: u32, step: f64) -> Vec<crate::test_support::Object> {
    use crate::test_support::Member2d;
    pattern_profile_objects(
        &[
            Member2d::Constraint,
            Member2d::Line([0.0, 0.0, step * f64::from(count - 1), 0.0]),
            Member2d::Line([0.0, 0.0, 0.0, 0.0]),
        ],
        &[201, 202],
        1,
        count,
        step,
    )
}

#[test]
fn producer_links_cover_wrappers_mirrors_nested_copies_and_unowned_part() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::{part_body, part_body_with_profile, Object};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};
    let put_words = |body: &mut [u8], at: usize, values: &[u32]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 4;
            body[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    };
    let put_reals = |body: &mut [u8], at: usize, values: &[f64]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 8;
            body[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let seed_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(10),
        role: None,
        generator: None,
        index: None,
    };
    let listed_pair = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];

    for carrier_fn in ["JMFastPatternFunction", "JMBodyPatternFunction"] {
        let mut objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body("Occ1", 12, 10),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: part_body_with_profile(carrier_fn, 68, 101),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        objects.extend(pattern_profile_for_doc(4, PI / 2.0));
        objects.sort_by_key(|object| object.id);
        let links = project_links(&classes, &objects, &listed_pair);
        assert_eq!(
            links.get(12),
            Some(&ProducerLink::GroupFeature {
                group: feature_id(11)
            }),
            "{carrier_fn}"
        );
        assert_eq!(links.get(99), None, "{carrier_fn} unrelated part");
    }

    let mut plane = vec![0_u8; 61 - 8];
    put_reals(&mut plane, 13, &[0.02, 0.0, 0.0]);
    put_reals(&mut plane, 37, &[1.0, 0.0, 0.0]);
    let fast_mirror_carrier = |plane_id: u32, seeds: Option<&[u32]>| {
        let mut body = part_body_with_profile("JMFastMirrorFunction", 68, plane_id);
        let name_end = body.len() - 68 - 4;
        if let Some(seeds) = seeds {
            let hdr_at = name_end + 88;
            let needed = name_end + 100 + seeds.len() * 20;
            if body.len() < needed {
                body.resize(needed, 0);
            }
            body[hdr_at..hdr_at + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
            body[hdr_at + 4..hdr_at + 8]
                .copy_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
            let mark = if seeds.is_empty() {
                0x10_u32
            } else {
                0x8000_0000_u32
            };
            body[hdr_at + 8..hdr_at + 12].copy_from_slice(&mark.to_le_bytes());
            for (idx, &seed) in seeds.iter().enumerate() {
                let at = name_end + 100 + idx * 20;
                body[at..at + 4].copy_from_slice(&seed.to_le_bytes());
            }
        }
        body
    };
    let fast_mirror_objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: dummy_wrapper_body("Occ1", 12, 10),
        },
        Object {
            id: 12,
            form: 1,
            flags: 0,
            body: fast_mirror_carrier(20, Some(&[10])),
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane.clone(),
        },
        Object {
            id: 99,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let links = project_links(&classes, &fast_mirror_objects, &listed_pair);
    assert_eq!(
        links.get(12),
        Some(&ProducerLink::Instance {
            group: feature_id(11),
            instance: InstanceIndex(vec![1]),
            of: Box::new(seed_name.clone()),
        })
    );
    assert_eq!(links.get(99), None);

    let listed_triple = [
        Listed {
            object: 9,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let seed9_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(9),
        role: None,
        generator: None,
        index: None,
    };
    for (carrier_seeds, expected) in [
        (
            Some(&[9_u32][..]),
            ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![1]),
                of: Box::new(seed9_name),
            },
        ),
        (
            Some(&[9_u32, 10][..]),
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
        (
            Some(&[][..]),
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
        (
            None,
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
    ] {
        let objs = vec![
            Object {
                id: 9,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body("Occ1", 12, 10),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: fast_mirror_carrier(20, carrier_seeds),
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
        ];
        let links = project_links(&classes, &objs, &listed_triple);
        assert_eq!(links.get(12), Some(&expected), "{carrier_seeds:?}");
    }

    let mirror_body = |seeds: &[u32], copies: u32| {
        let mut group = vec![0_u8; 341 - 8];
        let shift = 4 * seeds.len();
        put_words(&mut group, 92, &[u32::try_from(seeds.len()).unwrap()]);
        put_words(&mut group, 96, seeds);
        put_words(&mut group, 106 + shift, &[copies]);
        let name = b"JMMirrorCopyFunction\0";
        put_words(
            &mut group,
            232 + shift,
            &[u32::try_from(name.len()).unwrap()],
        );
        let name_at = 232 + shift + 4 - 8;
        group[name_at..name_at + name.len()].copy_from_slice(name);
        put_words(&mut group, 325 + shift, &[20]);
        group
    };
    let copy_list = mirror_copy_list_body(&[(10, 30)]);
    let listed_nested = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
        Listed {
            object: 14,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    for (copy_fn, expect_instance) in [("JMProtrusionFunction", true), ("JMCutoutFunction", false)]
    {
        let second_copy_list = mirror_copy_list_body(&[(30, 31)]);
        let objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: mirror_body(&[10], 15),
            },
            Object {
                id: 14,
                form: 2,
                flags: 0,
                body: mirror_body(&[30], 16),
            },
            Object {
                id: 15,
                form: 2,
                flags: 0,
                body: copy_list.clone(),
            },
            Object {
                id: 16,
                form: 2,
                flags: 0,
                body: second_copy_list,
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
            Object {
                id: 30,
                form: 1,
                flags: 0,
                body: part_body(copy_fn),
            },
            Object {
                id: 31,
                form: 1,
                flags: 0,
                body: part_body(copy_fn),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        let links = project_links(&classes, &objects, &listed_nested);
        if expect_instance {
            let first = ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![1]),
                of: Box::new(seed_name.clone()),
            };
            assert_eq!(links.get(30), Some(&first));
            assert_eq!(
                links.get(31),
                Some(&ProducerLink::Instance {
                    group: feature_id(14),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(TopoName::Instance {
                        feature: feature_id(11),
                        instance: InstanceIndex(vec![1]),
                        of: Box::new(seed_name.clone()),
                    }),
                })
            );
        } else {
            assert_eq!(
                links.get(30),
                Some(&ProducerLink::GroupFeature {
                    group: feature_id(11)
                })
            );
            assert_eq!(
                links.get(31),
                Some(&ProducerLink::Instance {
                    group: feature_id(14),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(TopoName::Generated {
                        kind: NameKind::Face,
                        feature: feature_id(11),
                        role: None,
                        generator: None,
                        index: None,
                    }),
                })
            );
        }
        assert_eq!(links.get(99), None);
    }

    let bad_objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: mirror_body(&[10], 15),
        },
        Object {
            id: 15,
            form: 2,
            flags: 0,
            body: mirror_copy_list_body(&[(999, 30)]),
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane.clone(),
        },
        Object {
            id: 30,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let bad_links = project_links(&classes, &bad_objects, &listed_pair);
    assert_eq!(bad_links.get(30), None);
}

#[test]
fn producer_links_order_smart_pattern_copies_by_arc_direction_and_guard_ambiguous_cases() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::{part_body, Object};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let seed_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(10),
        role: None,
        generator: None,
        index: None,
    };
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let build_links = |driver: u32, extra: Vec<Object>| {
        let mut objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: smart_group_body(
                    &["R0", "R1", "R2"],
                    &[10],
                    &[(30, "R1"), (31, "R2")],
                    driver,
                ),
            },
            Object {
                id: 30,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 40)]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 41)]),
            },
            Object {
                id: 40,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 41,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        objects.extend(extra);
        objects.sort_by_key(|object| object.id);
        project_links(&classes, &objects, &listed)
    };
    let inst = |k: i32| {
        Some(ProducerLink::Instance {
            group: feature_id(11),
            instance: InstanceIndex(vec![k]),
            of: Box::new(seed_name.clone()),
        })
    };
    let group_only = Some(ProducerLink::GroupFeature {
        group: feature_id(11),
    });

    let ccw = build_links(101, pattern_profile_directed(3, TAU / 3.0, 1));
    assert_eq!(ccw.get(40), inst(1).as_ref());
    assert_eq!(ccw.get(41), inst(2).as_ref());
    assert_eq!(ccw.get(99), None);

    let cw_full = build_links(101, pattern_profile_directed(3, TAU / 3.0, 0));
    assert_eq!(cw_full.get(40), inst(2).as_ref());
    assert_eq!(cw_full.get(41), inst(1).as_ref());
    assert_eq!(cw_full.get(99), None);

    let cw_partial = build_links(101, pattern_profile_directed(3, FRAC_PI_3, 0));
    assert_eq!(cw_partial.get(40), group_only.as_ref());
    assert_eq!(cw_partial.get(41), group_only.as_ref());
    assert_eq!(cw_partial.get(99), None);

    let linear = build_links(101, linear_pattern_profile_for_doc(3, 0.015));
    assert_eq!(linear.get(40), inst(1).as_ref());
    assert_eq!(linear.get(41), inst(2).as_ref());
    assert_eq!(linear.get(99), None);

    let curve = build_links(
        300,
        vec![Object {
            id: 300,
            form: 21,
            flags: 0,
            body: vec![0; 16],
        }],
    );
    assert_eq!(curve.get(40), group_only.as_ref());
    assert_eq!(curve.get(41), group_only.as_ref());
    assert_eq!(curve.get(99), None);
}

fn project_with_losses(
    classes: &[&str],
    objects: &[crate::test_support::Object],
    listed: &[crate::feature_list::Listed],
) -> (
    cadmpeg_ir::CadIr,
    crate::face_names::ProducerLinks,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::feature_list::Kind;
    use crate::psm::{Cluster, SpaceMap, TypeTable};
    use crate::test_support::{cluster_and_map, type_table};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    use cadmpeg_ir::CadIr;

    let (bytes, map) = cluster_and_map(objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(classes, &[])).unwrap();
    let mut ir = CadIr::empty();
    for entry in listed {
        let operation = match entry.kind {
            Kind::Group => FeatureOperation::unresolved(OperationFamily::Pattern),
            Kind::Function(_) => FeatureOperation::unresolved(OperationFamily::Extrude),
            Kind::Construction(_) => FeatureOperation::unresolved(OperationFamily::Datum),
            Kind::Folder(_) | Kind::Other(_) | Kind::Unreadable => continue,
        };
        ir.design.features.push(Feature::new(
            feature_id(entry.object),
            FeatureDefinition::new(operation),
        ));
    }
    let mut losses = Vec::new();
    let links = super::super::project(&cluster, &types, listed, &mut ir, &mut losses);
    (ir, links, losses)
}

fn carrier_with_seed_list(
    carrier_fn: &str,
    slot_offset: usize,
    slot_target: u32,
    list_offset: usize,
    seeds: Option<&[u32]>,
    truncate: bool,
) -> Vec<u8> {
    use crate::test_support::part_body_with_profile;
    let mut body = part_body_with_profile(carrier_fn, slot_offset, slot_target);
    let name_end = body.len() - slot_offset - 4;
    if let Some(seeds) = seeds {
        let hdr_at = name_end + list_offset;
        let first_at = hdr_at + 12;
        let needed = if truncate {
            first_at + 4
        } else {
            first_at + seeds.len() * 20
        };
        if body.len() < needed {
            body.resize(needed, 0);
        }
        body[hdr_at..hdr_at + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
        body[hdr_at + 4..hdr_at + 8]
            .copy_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
        let mark = if seeds.is_empty() {
            0x10_u32
        } else {
            0x8000_0000_u32
        };
        body[hdr_at + 8..hdr_at + 12].copy_from_slice(&mark.to_le_bytes());
        if !truncate {
            for (idx, &seed) in seeds.iter().enumerate() {
                let at = first_at + idx * 20;
                body[at..at + 4].copy_from_slice(&seed.to_le_bytes());
            }
        }
    }
    body
}

fn pattern_seed_ids(
    ir: &cadmpeg_ir::CadIr,
    group: u32,
) -> Option<Vec<cadmpeg_ir::design::ids::FeatureId>> {
    let fid = feature_id(group);
    let feat = ir.design.features.iter().find(|f| f.id == fid)?;
    let FeatureOperation::Pattern(pat) = &feat.definition.operation else {
        return None;
    };
    let PatternSeeds::Features { features, .. } = &pat.seeds else {
        return None;
    };
    let Picks::Named(members) = &features.picks else {
        return None;
    };
    members
        .as_slice()
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::FeatureResult(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn fast_mirror_carrier_seed_list_reads_all_seeds_empty_invalid_and_missing() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::{part_body, Object};

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let mut plane = vec![0_u8; 61 - 8];
    plane[13 - 8..13].copy_from_slice(&0.02_f64.to_le_bytes());
    plane[37 - 8..37].copy_from_slice(&1.0_f64.to_le_bytes());
    let listed = [
        Listed {
            object: 9,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 13,
            kind: Kind::Function(Some("JMCutoutFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
        Listed {
            object: 14,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
    ];
    let build = |wrapper_seed: u32, carrier_seeds: &[u32], truncate: bool| {
        let objects = vec![
            Object {
                id: 9,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body("Occ1", 12, wrapper_seed),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: carrier_with_seed_list(
                    "JMFastMirrorFunction",
                    68,
                    20,
                    88,
                    Some(carrier_seeds),
                    truncate,
                ),
            },
            Object {
                id: 13,
                form: 1,
                flags: 0,
                body: part_body("JMCutoutFunction"),
            },
            Object {
                id: 14,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
            Object {
                id: 999,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        project_with_losses(&classes, &objects, &listed)
    };

    let (ir, links, losses) = build(10, &[13, 9, 10], false);
    assert_eq!(
        pattern_seed_ids(&ir, 11),
        Some(vec![feature_id(13), feature_id(9), feature_id(10)])
    );
    assert_eq!(
        links.get(12),
        Some(&ProducerLink::GroupFeature {
            group: feature_id(11)
        })
    );
    assert!(losses.is_empty(), "{losses:?}");

    let (ir, links, losses) = build(10, &[], false);
    assert_eq!(pattern_seed_ids(&ir, 11), None);
    assert_eq!(
        links.get(12),
        Some(&ProducerLink::GroupFeature {
            group: feature_id(11)
        })
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "feature.pattern-unread");
    assert!(losses[0].message.contains("lists no seed feature"));

    let (ir, _, losses) = build(10, &[9, 10], true);
    assert_eq!(pattern_seed_ids(&ir, 11), None);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "feature.pattern-unread");
    assert!(losses[0].message.contains("seed list does not read"));

    for (bad_seed, expected_msg) in [(999, "0x3e7"), (14, "0xe")] {
        let (ir, _, losses) = build(10, &[9, bad_seed], false);
        assert_eq!(pattern_seed_ids(&ir, 11), None, "bad seed {bad_seed}");
        assert_eq!(losses.len(), 1, "bad seed {bad_seed}");
        assert_eq!(losses[0].code.local_code(), "feature.pattern-unread");
        assert!(
            losses[0].message.contains(expected_msg),
            "{}",
            losses[0].message
        );
    }
}

#[test]
fn mirror_copy_list_without_result_group_header_is_rejected() {
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::{part_body, Object};

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let mut plane = vec![0_u8; 61 - 8];
    plane[13 - 8..13].copy_from_slice(&0.02_f64.to_le_bytes());
    plane[37 - 8..37].copy_from_slice(&1.0_f64.to_le_bytes());
    let mirror_body = |seeds: &[u32], copies: u32| {
        let mut group = vec![0_u8; 341 - 8];
        let shift = 4 * seeds.len();
        group[92 - 8..92 - 4].copy_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
        for (idx, &seed) in seeds.iter().enumerate() {
            let at = 96 - 8 + idx * 4;
            group[at..at + 4].copy_from_slice(&seed.to_le_bytes());
        }
        group[106 + shift - 8..106 + shift - 4].copy_from_slice(&copies.to_le_bytes());
        let name = b"JMMirrorCopyFunction\0";
        group[232 + shift - 8..232 + shift - 4]
            .copy_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
        let name_at = 236 + shift - 8;
        group[name_at..name_at + name.len()].copy_from_slice(name);
        group[325 + shift - 8..325 + shift - 4].copy_from_slice(&20_u32.to_le_bytes());
        group
    };
    let mut raw_list = vec![0_u8; 164 + 37 - 8];
    raw_list[58 + 22 - 8..58 + 22 - 4].copy_from_slice(&30_u32.to_le_bytes());
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
        Listed {
            object: 14,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: mirror_body(&[10], 15),
        },
        Object {
            id: 14,
            form: 2,
            flags: 0,
            body: mirror_body(&[30], 0),
        },
        Object {
            id: 15,
            form: 2,
            flags: 0,
            body: raw_list,
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane,
        },
        Object {
            id: 30,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let (ir, links, losses) = project_with_losses(&classes, &objects, &listed);
    assert_eq!(links.get(30), None);
    assert_eq!(pattern_seed_ids(&ir, 14), None);
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.pattern-unread"));
}

#[test]
fn pattern_tables_producer_links_use_active_occurrence_positions() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::pattern_tables as tables;
    use crate::test_support::{Member2d, PatternSpec};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};

    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 13,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    for (direction, instance) in [(1, 2), (0, 1)] {
        let arc = [Member2d::DirectedArc([0.0, 0.0, 0.01, 0.0, TAU], direction)];
        let spec = PatternSpec {
            frame: &XY,
            seed: 13,
            kind: 2,
            counts: [3, 1],
            steps: [TAU / 3.0, 0.0],
            geometry: &arc,
            guid: true,
        };
        for with_table in [false, true] {
            let entries = [[0, 0, 0, 0], [1, 0, 1, 1], [2, 0, 0, 0]];
            let mut objects =
                tables::table_objects(&spec, with_table.then_some(entries.as_slice()));
            objects.retain(|object| object.id != 12);
            objects
                .iter_mut()
                .find(|object| object.id == 11)
                .unwrap()
                .body = tables::smart_body([3, 1], &[0, 0, 1], &[10, 13], &[(30, 2)]);
            objects.push(tables::object(30, 2, tables::smart_results(&[40, 41])));
            objects.push(tables::object(
                40,
                1,
                tables::chained("JMProtrusionFunction", 13),
            ));
            objects.push(tables::object(
                41,
                1,
                tables::chained("JMProtrusionFunction", 40),
            ));
            objects.sort_by_key(|object| object.id);
            let links = project_links(
                &dressup_pattern_classes("CLSID_JMPattern3dCurve"),
                &objects,
                &listed,
            );
            for (copy, seed) in [(40, 10), (41, 13)] {
                assert_eq!(
                    links.get(copy),
                    Some(&ProducerLink::Instance {
                        group: feature_id(11),
                        instance: InstanceIndex(vec![instance]),
                        of: Box::new(TopoName::Generated {
                            kind: NameKind::Face,
                            feature: feature_id(seed),
                            role: None,
                            generator: None,
                            index: None
                        }),
                    })
                );
            }
        }
    }
}

#[test]
fn pattern_tables_repeated_copy_names_keep_stored_order_and_seed_ownership() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::pattern_tables as tables;
    use crate::test_support::{Member2d, PatternSpec};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};

    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 13,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let geometry = [
        Member2d::Line([0.0, 0.0, 0.03, 0.0]),
        Member2d::Line([0.03, 0.0, 0.03, 0.02]),
    ];
    let spec = PatternSpec {
        frame: &XY,
        seed: 13,
        kind: 1,
        counts: [3, 1],
        steps: [0.015, 0.0],
        geometry: &geometry,
        guid: true,
    };
    let entries = [[0, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0]];
    let mut objects = tables::table_objects(&spec, Some(&entries));
    objects.retain(|object| object.id != 12);
    objects
        .iter_mut()
        .find(|object| object.id == 11)
        .unwrap()
        .body = tables::smart_body([3, 1], &[0, 1, 1], &[13, 10], &[(31, 1), (30, 1)]);
    for (id, parts, previous) in [(31, [43, 42], 13), (30, [41, 40], 42)] {
        objects.push(tables::object(id, 2, tables::smart_results(&parts)));
        objects.push(tables::object(
            parts[0],
            1,
            tables::chained("JMProtrusionFunction", previous),
        ));
        objects.push(tables::object(
            parts[1],
            1,
            tables::chained("JMProtrusionFunction", parts[0]),
        ));
    }
    objects.sort_by_key(|object| object.id);
    let (ir, links, losses) = project_with_losses(
        &dressup_pattern_classes("CLSID_JMPattern3dCurve"),
        &objects,
        &listed,
    );
    assert!(losses.is_empty());
    assert_eq!(
        pattern_seed_ids(&ir, 11),
        Some(vec![feature_id(13), feature_id(10)])
    );
    assert_eq!(links.get(13), None);
    assert_eq!(links.get(10), None);
    for (copy, seed, position) in [(43, 13, 1), (42, 10, 1), (41, 13, 2), (40, 10, 2)] {
        assert_eq!(
            links.get(copy),
            Some(&ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![position]),
                of: Box::new(TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature_id(seed),
                    role: None,
                    generator: None,
                    index: None,
                }),
            })
        );
    }
}

#[test]
fn curve_smart_pattern_assigns_copy_instance_links() {
    use crate::face_names::ProducerLink;
    use crate::feature_list::{Kind, Listed};
    use crate::test_support::Object;
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};

    let mut classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    classes.push("CLSID_JMTopologyProxy");
    let proxy_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "CLSID_JMTopologyProxy")
            .unwrap(),
    )
    .unwrap();
    let double_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "Double Value Object")
            .unwrap(),
    )
    .unwrap();
    let curve_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "CLSID_JMPattern3dCurve")
            .unwrap(),
    )
    .unwrap();
    let radius_m = 0.0115;
    let pitch_m = TAU * radius_m / 3.0;
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 13,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let mut group_body = crate::test_support::pattern_tables::smart_body(
        [3, 1],
        &[0, 1, 1],
        &[13, 10],
        &[(31, 1), (30, 2)],
    );
    let fn_name = b"JMSmartPatternFunction\0";
    let name_end = crate::proxy::counted_name_end(&group_body, fn_name).unwrap();
    group_body[name_end + 68..name_end + 72].copy_from_slice(&300_u32.to_le_bytes());
    let mut objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 13,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: group_body,
        },
        Object {
            id: 30,
            form: 2,
            flags: 0,
            body: crate::test_support::pattern_tables::smart_results(&[41, 40]),
        },
        Object {
            id: 31,
            form: 2,
            flags: 0,
            body: crate::test_support::pattern_tables::smart_results(&[43, 42]),
        },
        Object {
            id: 40,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 41,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 42,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 43,
            form: 1,
            flags: 0,
            body: crate::test_support::part_body("JMProtrusionFunction"),
        },
        Object {
            id: 290,
            form: proxy_form,
            flags: 0,
            body: curve_circle_proxy_body(radius_m),
        },
        Object {
            id: 291,
            form: double_form,
            flags: 0,
            body: curve_double_body(3.0),
        },
        Object {
            id: 292,
            form: double_form,
            flags: 0,
            body: curve_double_body(pitch_m),
        },
        Object {
            id: 300,
            form: curve_form,
            flags: 0,
            body: curve_driver_body(3, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
        },
    ];
    objects.sort_by_key(|object| object.id);
    let (_, links, losses) = project_with_losses(&classes, &objects, &listed);
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.pattern-curve-assumed"));
    assert!(!losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.pattern-unread"));
    for (copy, seed, position) in [(43, 13, 1), (42, 10, 1), (41, 13, 2), (40, 10, 2)] {
        assert_eq!(
            links.get(copy),
            Some(&ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![position]),
                of: Box::new(TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature_id(seed),
                    role: None,
                    generator: None,
                    index: None,
                }),
            })
        );
    }
}
