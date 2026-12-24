// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::*;

fn project_links(
    classes: &[&str],
    objects: &[crate::test_support::Object],
    listed: &[crate::features::Listed],
) -> crate::face_names::ProducerLinks {
    use crate::features::Kind;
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
        ir.design.features.push(Feature {
            id: feature_id(entry.object),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        });
    }
    let mut losses = Vec::new();
    super::super::project(&cluster, &types, listed, &mut ir, &mut losses)
}

fn pattern_profile_directed(
    count: u32,
    step: f64,
    direction: u8,
) -> Vec<crate::test_support::Object> {
    use crate::test_support::{profile_group, Member2d};
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = profile_group(
        100,
        &XY,
        1,
        200,
        &[
            Member2d::Constraint,
            Member2d::DirectedArc([0.020, 0.015, 0.01, 0.0, TAU], direction),
        ],
    );
    let mut p2d = vec![0_u8; 20];
    for word in [0x10_u32, 0x8000_0000, 201] {
        p2d.extend_from_slice(&word.to_le_bytes());
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&2_u32.to_le_bytes());
    p2d[base + 26..base + 30].copy_from_slice(&count.to_le_bytes());
    p2d[base + 30..base + 34].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 34..base + 42].copy_from_slice(&step.to_le_bytes());
    for object in &mut objects {
        if object.id == 200 {
            object.form = 20;
            object.body = p2d.clone();
        }
    }
    objects
}

fn linear_pattern_profile_for_doc(count: u32, step: f64) -> Vec<crate::test_support::Object> {
    use crate::test_support::{profile_group, Member2d};
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = profile_group(
        100,
        &XY,
        1,
        200,
        &[
            Member2d::Constraint,
            Member2d::Line([0.0, 0.0, step * f64::from(count - 1), 0.0]),
            Member2d::Line([0.0, 0.0, 0.0, 0.0]),
        ],
    );
    let mut p2d = vec![0_u8; 20];
    for id in [201_u32, 202] {
        for word in [0x10_u32, 0x8000_0000, id] {
            p2d.extend_from_slice(&word.to_le_bytes());
        }
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 26..base + 30].copy_from_slice(&count.to_le_bytes());
    p2d[base + 30..base + 34].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 34..base + 42].copy_from_slice(&step.to_le_bytes());
    for object in &mut objects {
        if object.id == 200 {
            object.form = 20;
            object.body = p2d.clone();
        }
    }
    objects
}

#[test]
fn producer_links_cover_wrappers_mirrors_nested_copies_and_unowned_part() {
    use crate::face_names::ProducerLink;
    use crate::features::{Kind, Listed};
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

    // Multi-seed, empty-list, and single-seed-mismatch JMFastMirrorFunction carriers.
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
    let mirror_copy_list = |entries: &[(u32, u32)]| {
        let mut object = vec![0_u8; 48];
        object[32..36].copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        for word in [36, 40, 44] {
            object[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
        }
        for (index, &(seed_id, _)) in entries.iter().enumerate() {
            counted(&mut object, format!("OccFor{seed_id}\0").as_bytes());
            object.extend_from_slice(&1_u32.to_le_bytes());
            if index + 1 < entries.len() {
                object.extend_from_slice(&1_u32.to_le_bytes());
            }
        }
        object.push(3);
        object.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        object.resize(object.len() + entries.len().div_ceil(8), 0);
        for &(_, copy_id) in entries {
            object.extend_from_slice(&copy_id.to_le_bytes());
            object.push(4);
            object.push(0);
        }
        object
    };
    let copy_list = mirror_copy_list(&[(10, 30)]);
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
        let second_copy_list = mirror_copy_list(&[(30, 31)]);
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

    // Mismatched OccFor<seed_id> entry refuses to link the mirror copy list.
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
            body: mirror_copy_list(&[(999, 30)]),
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
    use crate::features::{Kind, Listed};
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
                body: smart_result_group_body(&[40]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: smart_result_group_body(&[41]),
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
