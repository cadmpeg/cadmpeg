// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::{MirrorOrientation, MirrorPivot, MirrorReversal};
use cadmpeg_ir::report::Severity;

use super::{Cluster, Placements, TypeTable};
use crate::psm::SpaceMap;
use crate::test_support::{
    cluster_and_map, cluster_table, decode, document, relation_list_body, type_table, Object,
};

fn occurrence_body(site: u32, state: u32, translation_m: [f64; 3]) -> Vec<u8> {
    let mut raw = vec![0_u8; 264];
    raw[16..20].copy_from_slice(&state.to_le_bytes());
    raw[113..117].copy_from_slice(&site.to_le_bytes());
    for (idx, val) in IDENTITY.into_iter().enumerate() {
        raw[125 + idx * 8..125 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in translation_m.into_iter().enumerate() {
        raw[197 + idx * 8..197 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    raw[221..229].copy_from_slice(&1.0_f64.to_le_bytes());
    raw[8..].to_vec()
}

fn references_collection_body(entries: &[(u32, Option<&str>)]) -> Vec<u8> {
    let mut raw = vec![0_u8; 20];
    raw[15] = 3;
    raw[16..20].copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    let bitmap_len = entries.len().div_ceil(8);
    raw.resize(20 + bitmap_len, 0);
    for &(id, name) in entries {
        raw.extend_from_slice(&id.to_le_bytes());
        match name {
            Some(text) => {
                let len = u8::try_from((text.len() + 1) * 4).unwrap();
                raw.push(len);
                raw.extend_from_slice(text.as_bytes());
                raw.push(0);
            }
            None => raw.push(0),
        }
    }
    raw[8..].to_vec()
}

fn site_link(path: &str) -> Vec<u8> {
    let mut out = vec![0_u8; 12];
    out.extend_from_slice(&crate::layout::file_moniker::CLSID_VALUE);
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&u32::try_from(path.len() + 1).unwrap().to_le_bytes());
    out.extend_from_slice(path.as_bytes());
    out.push(0);
    out.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    out
}

fn ref_plane_body(origin_m: [f64; 3], normal: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 100];
    for (idx, val) in origin_m.into_iter().enumerate() {
        bytes[13 - 8 + idx * 8..13 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in normal.into_iter().enumerate() {
        bytes[37 - 8 + idx * 8..37 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    bytes
}

fn ext_ref_body(
    mode: u32,
    seed_rotation: [f64; 9],
    seed_translation_m: [f64; 3],
    axis_code: u32,
    axis_vec: [f64; 3],
) -> Vec<u8> {
    let mut bytes = vec![0_u8; 240 - 8];
    bytes[56 - 8..60 - 8].copy_from_slice(&mode.to_le_bytes());
    for (idx, val) in seed_rotation.into_iter().enumerate() {
        bytes[68 - 8 + idx * 8..68 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in seed_translation_m.into_iter().enumerate() {
        bytes[140 - 8 + idx * 8..140 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    bytes[164 - 8..172 - 8].copy_from_slice(&1.0_f64.to_le_bytes());
    bytes[172 - 8] = 1;
    bytes[175 - 8..179 - 8].copy_from_slice(&axis_code.to_le_bytes());
    for (idx, val) in axis_vec.into_iter().enumerate() {
        bytes[203 - 8 + idx * 8..203 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    bytes
}

fn push_ref_block(out: &mut Vec<u8>, target: u32) {
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&20_u32.to_le_bytes());
    for ch in "References".encode_utf16() {
        out.extend_from_slice(&ch.to_le_bytes());
    }
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.extend_from_slice(&target.to_le_bytes());
}

fn mirror_copy_body(name: &str, plane: u32, pairs: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0_u32.to_le_bytes());
    let units: Vec<u16> = name.encode_utf16().collect();
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&plane.to_le_bytes());
    body.extend_from_slice(&[0_u8; 16]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_ref_block(&mut body, 20);
    body.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
    for &(seed, copy, ext_ref) in pairs {
        push_ref_block(&mut body, seed);
        body.extend_from_slice(&copy.to_le_bytes());
        body.extend_from_slice(&ext_ref.to_le_bytes());
        push_ref_block(&mut body, copy);
    }
    body.resize(body.len() + 107, 0);
    body
}

fn ground_body(occ: u32, rotation: [f64; 9], translation: [f64; 3]) -> Vec<u8> {
    let mut body = vec![0_u8; 127 - 8];
    body[0..4].copy_from_slice(&occ.to_le_bytes());
    for (idx, val) in rotation.into_iter().enumerate() {
        body[12 - 8 + idx * 8..12 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in translation.into_iter().enumerate() {
        body[84 - 8 + idx * 8..84 - 8 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    body[108 - 8..116 - 8].copy_from_slice(&1.0_f64.to_le_bytes());
    body
}

const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

fn build_chained_mirror_doc(corrupt_second_copy: bool) -> Vec<u8> {
    // Seed 20 at (0.02, 0.03, 0.05) with identity rotation.
    // Plane 100 at z = 0, normal (0, 0, 1).
    // Mirror A (id 300) reflects 20 across z=0 with Z reversal -> copy 21 at (0.02, 0.03, -0.05), R = I.
    // Plane 101 at x = 0, normal (1, 0, 0).
    // Mirror B (id 250 < 300!) reflects 21 across x=0 with X reversal -> copy 22 at (-0.02, 0.03, -0.05), R = I.
    let classes = [
        "References Collection Object",
        "CLSID_JAsmReference",
        "CLSID_JSite",
        "Constraints Collection Object",
        "CLSID_JAsmGroundConstraint",
        "ReferencePlaneObject",
        "CLSID_JExtRefObject",
        "CLSID_JAssemblyCopyFeature",
    ];
    let t20 = [0.02, 0.03, 0.05];
    let t21 = [0.02, 0.03, -0.05];
    let t22 = if corrupt_second_copy {
        [0.99, 0.03, -0.05]
    } else {
        [-0.02, 0.03, -0.05]
    };

    let objects = vec![
        Object {
            id: 7,
            form: 0,
            flags: 0x2000,
            body: references_collection_body(&[
                (20, Some("a:1")),
                (21, Some("a:2")),
                (22, Some("a:3")),
            ]),
        },
        Object {
            id: 8,
            form: 3,
            flags: 0x2000,
            body: relation_list_body(&[30]),
        },
        Object {
            id: 10,
            form: 2,
            flags: 0x2000,
            body: vec![0; 16],
        },
        Object {
            id: 20,
            form: 1,
            flags: 0x2000,
            body: occurrence_body(10, 2, t20),
        },
        Object {
            id: 21,
            form: 1,
            flags: 0x2000,
            body: occurrence_body(10, 2, t21),
        },
        Object {
            id: 22,
            form: 1,
            flags: 0x2000,
            body: occurrence_body(10, 2, t22),
        },
        Object {
            id: 30,
            form: 4,
            flags: 0x2000,
            body: ground_body(20, IDENTITY, t20),
        },
        Object {
            id: 100,
            form: 5,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        },
        Object {
            id: 101,
            form: 5,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        },
        Object {
            id: 200,
            form: 6,
            flags: 0x2000,
            body: ext_ref_body(5, IDENTITY, t20, 0, [0.0, 0.0, 1.0]),
        },
        Object {
            id: 201,
            form: 6,
            flags: 0x2000,
            body: ext_ref_body(5, IDENTITY, t21, 1, [1.0, 0.0, 0.0]),
        },
        Object {
            id: 250,
            form: 7,
            flags: 0x2000,
            body: mirror_copy_body("MirrorB", 101, &[(21, 22, 201)]),
        },
        Object {
            id: 300,
            form: 7,
            flags: 0x2000,
            body: mirror_copy_body("MirrorA", 100, &[(20, 21, 200)]),
        },
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
        ("JSite10/\u{1}Ole", site_link("C:\\a\\part.par")),
    ];
    document(&streams)
}

#[test]
fn chained_assembly_mirrors_order_topologically_and_settle_grounding() {
    let result = decode(build_chained_mirror_doc(false));
    let validation = validate_neutral(result.ir()).unwrap();
    let bad: Vec<_> = validation
        .findings
        .iter()
        .filter(|f| f.severity >= Severity::Warning)
        .collect();
    assert!(bad.is_empty(), "unexpected validation findings: {bad:?}");
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code())
        .collect();
    assert!(!losses.contains(&"assembly.ground-disagrees"));
    assert!(!losses.contains(&"feature.kind-unknown"));
    assert!(!losses.contains(&"assembly.copy-operands-pending"));
    let features = &result.ir().design.features;
    assert_eq!(features.len(), 2);
    let ordered: Vec<&cadmpeg_ir::design::feature::Feature> = result
        .ir()
        .design
        .containers
        .iter()
        .flat_map(cadmpeg_ir::design::container::Container::members)
        .filter_map(|member| match member {
            cadmpeg_ir::design::refs::Member::Feature(id) => {
                features.iter().find(|feature| feature.id == *id)
            }
            cadmpeg_ir::design::refs::Member::Container(_) => None,
        })
        .collect();
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].name.as_deref(), Some("MirrorA"));
    assert_eq!(ordered[1].name.as_deref(), Some("MirrorB"));
    let FeatureOperation::MirrorComponents(first) = &ordered[0].definition.operation else {
        panic!("expected MirrorComponents");
    };
    assert_eq!(
        first.results[0].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::Z,
            about: Some(MirrorPivot::Origin),
        })
    );
    let FeatureOperation::MirrorComponents(second) = &ordered[1].definition.operation else {
        panic!("expected MirrorComponents");
    };
    assert_eq!(
        second.results[0].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::X,
            about: Some(MirrorPivot::Origin),
        })
    );
}

#[test]
fn mismatched_mirror_placement_falls_back_to_native_and_reports_ground_disagreement() {
    let result = decode(build_chained_mirror_doc(true));
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code())
        .collect();
    // MirrorA (300) still decodes, while MirrorB (250) fails geometric check and stays native.
    assert_eq!(
        losses
            .iter()
            .filter(|&&c| c == "assembly.ground-disagrees")
            .count(),
        1
    );
    assert!(losses.contains(&"feature.kind-unknown"));
    assert!(losses.contains(&"assembly.copy-operands-pending"));
}

#[test]
fn opposite_hand_assembly_mirror_projects_with_none_orientation_and_rejects_site_mismatch() {
    let classes = [
        "References Collection Object",
        "CLSID_JAsmReference",
        "CLSID_JSite",
        "Constraints Collection Object",
        "CLSID_JAsmGroundConstraint",
        "ReferencePlaneObject",
        "CLSID_JExtRefObject",
        "CLSID_JAssemblyCopyFeature",
    ];
    let t_seed = [0.1, 0.2, 0.05];
    let t_copy = [0.1, 0.2, -0.05];
    let build = |copy_site: u32, mode: u32| {
        let objects = [
            Object {
                id: 7,
                form: 0,
                flags: 0x2000,
                body: references_collection_body(&[(20, Some("a:1")), (21, Some("a_mir:1"))]),
            },
            Object {
                id: 8,
                form: 3,
                flags: 0x2000,
                body: relation_list_body(&[30]),
            },
            Object {
                id: 10,
                form: 2,
                flags: 0x2000,
                body: vec![0; 16],
            },
            Object {
                id: 11,
                form: 2,
                flags: 0x2000,
                body: vec![0; 16],
            },
            Object {
                id: 20,
                form: 1,
                flags: 0x2000,
                body: occurrence_body(10, 2, t_seed),
            },
            Object {
                id: 21,
                form: 1,
                flags: 0x2000,
                body: occurrence_body(copy_site, 2, t_copy),
            },
            Object {
                id: 30,
                form: 4,
                flags: 0x2000,
                body: ground_body(20, IDENTITY, t_seed),
            },
            Object {
                id: 100,
                form: 5,
                flags: 0x2000,
                body: ref_plane_body([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            },
            Object {
                id: 200,
                form: 6,
                flags: 0x2000,
                body: ext_ref_body(mode, IDENTITY, t_seed, 0, [0.0, 0.0, 1.0]),
            },
            Object {
                id: 300,
                form: 7,
                flags: 0x2000,
                body: mirror_copy_body("MirrorOpposite", 100, &[(20, 21, 200)]),
            },
        ];
        let (cluster, map) = cluster_and_map(&objects);
        let streams = [
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
            ("JSite10/\u{1}Ole", site_link("C:\\a\\part.par")),
            ("JSite11/\u{1}Ole", site_link("C:\\a\\part_mir.par")),
        ];
        document(&streams)
    };

    let ok = decode(build(11, 1));
    let validation = validate_neutral(ok.ir()).unwrap();
    let bad: Vec<_> = validation
        .findings
        .iter()
        .filter(|f| f.severity >= Severity::Warning)
        .collect();
    assert!(bad.is_empty(), "unexpected validation findings: {bad:?}");
    let ok_losses: Vec<_> = ok
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code())
        .collect();
    assert!(!ok_losses.contains(&"assembly.ground-disagrees"));
    assert!(!ok_losses.contains(&"feature.kind-unknown"));
    let FeatureOperation::MirrorComponents(mirror) =
        &ok.ir().design.features[0].definition.operation
    else {
        panic!("expected MirrorComponents");
    };
    assert_eq!(mirror.results[0].orientation, None);

    // Opposite-hand mode word 1 with identical site must be refused.
    let mismatch = decode(build(10, 1));
    let mismatch_losses: Vec<_> = mismatch
        .report()
        .losses
        .iter()
        .map(|l| l.code.local_code())
        .collect();
    assert!(mismatch_losses.contains(&"assembly.ground-disagrees"));
    assert!(mismatch_losses.contains(&"feature.kind-unknown"));
}

#[test]
fn a_mirror_without_pairs_does_not_read() {
    let objects = [
        Object {
            id: 100,
            form: 0,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        },
        Object {
            id: 300,
            form: 1,
            flags: 0x2000,
            body: mirror_copy_body("Mirror", 100, &[]),
        },
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let table = type_table(&["ReferencePlaneObject", "CLSID_JAssemblyCopyFeature"], &[]);
    let types = TypeTable::parse(&table).unwrap();
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&cluster, &maps).unwrap();
    let mirror = cluster.object(300).unwrap();
    assert!(super::read_mirror(&cluster, &types, &Placements::new(), &mirror).is_none());
}
