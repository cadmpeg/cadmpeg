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

fn assembly_copy_document(
    seeds: &[crate::test_support::OccurrenceSpec],
    copies: &[crate::test_support::OccurrenceSpec],
    excluded: &[u32],
    externals: &[Option<Vec<u8>>],
    alter: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    assembly_copy_document_with_plane(seeds, copies, excluded, externals, None, alter)
}

fn assembly_copy_document_with_plane(
    seeds: &[crate::test_support::OccurrenceSpec],
    copies: &[crate::test_support::OccurrenceSpec],
    excluded: &[u32],
    externals: &[Option<Vec<u8>>],
    plane: Option<Vec<u8>>,
    alter: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    let classes = [
        "References Collection Object",
        "CLSID_JAsmReference",
        "CLSID_JSite",
        "ReferencePlaneObject",
        "CLSID_JExtRefObject",
        "CLSID_JAssemblyCopyFeature",
        "CLSID_JAssemblyCopyReference",
        "JAsmRefPlane",
    ];
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0x2000,
        body,
    };
    let mut objects = vec![
        object(10, 2, vec![0; 16]),
        object(11, 2, vec![0; 16]),
        object(
            100,
            if plane.is_some() { 7 } else { 3 },
            plane.unwrap_or_else(|| ref_plane_body([0.0; 3], [1.0, 0.0, 0.0])),
        ),
        object(600, 6, vec![0; 16]),
    ];
    let entries: Vec<_> = seeds
        .iter()
        .chain(copies)
        .map(|spec| (spec.id, None))
        .collect();
    objects.push(object(7, 0, references_collection_body(&entries)));
    for spec in seeds.iter().chain(copies) {
        let mut body = occurrence_body(spec.site, 2, spec.translation);
        for (index, value) in spec.rotation.into_iter().enumerate() {
            body[125 - 8 + index * 8..133 - 8 + index * 8].copy_from_slice(&value.to_le_bytes());
        }
        objects.push(object(spec.id, 1, body));
    }
    let mut copy = mirror_copy_body("Mirror", 100, &[]);
    let end = 8 + 2 * "Mirror".len();
    copy.truncate(end + 28);
    copy.extend_from_slice(&u32::try_from(excluded.len()).unwrap().to_le_bytes());
    for &seed in excluded {
        push_ref_block(&mut copy, seed);
    }
    copy.extend_from_slice(&u32::try_from(copies.len()).unwrap().to_le_bytes());
    for (index, (seed, result)) in seeds.iter().zip(copies).enumerate() {
        let external = 200 + u32::try_from(index).unwrap();
        push_ref_block(&mut copy, seed.id);
        copy.extend_from_slice(&result.id.to_le_bytes());
        copy.extend_from_slice(&external.to_le_bytes());
        push_ref_block(&mut copy, result.id);
        if let Some(bytes) = &externals[index] {
            objects.push(object(external, 4, bytes.clone()));
        }
    }
    copy.resize(copy.len() + 107, 0);
    alter(&mut copy);
    objects.push(object(300, 5, copy));
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
        ("JSite10/\u{1}Ole", site_link("C:\\a\\part.par")),
        ("JSite11/\u{1}Ole", site_link("C:\\a\\part_mir.par")),
    ])
}

fn placed(id: u32, site: u32, translation: [f64; 3]) -> crate::test_support::OccurrenceSpec {
    crate::test_support::OccurrenceSpec {
        translation,
        ..crate::test_support::OccurrenceSpec::at_identity(id, site)
    }
}

fn typed_mirror(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> &cadmpeg_ir::design::ops::assembly::MirrorComponents {
    result
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::MirrorComponents(mirror) => Some(mirror.as_ref()),
            _ => None,
        })
        .unwrap()
}

fn has_loss(result: &cadmpeg_ir::codec::DecodeResult, code: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == code)
}

fn assert_placed_once(result: &cadmpeg_ir::codec::DecodeResult, expected: &[(u32, [f64; 3])]) {
    assert_eq!(result.ir().model.occurrences.len(), expected.len());
    for (id, position_mm) in expected {
        let occurrence = super::super::occurrence_id(*id);
        let placed: Vec<_> = result
            .ir()
            .model
            .occurrences
            .iter()
            .filter(|item| item.id == occurrence)
            .collect();
        assert_eq!(placed.len(), 1);
        let transform = placed[0].transform.unwrap();
        let rows = transform.affine_rows();
        for axis in 0..3 {
            assert!((rows[axis][3] - position_mm[axis]).abs() < 1e-9);
        }
        let determinant = rows[0][0] * (rows[1][1] * rows[2][2] - rows[1][2] * rows[2][1])
            - rows[0][1] * (rows[1][0] * rows[2][2] - rows[1][2] * rows[2][0])
            + rows[0][2] * (rows[1][0] * rows[2][1] - rows[1][1] * rows[2][0]);
        assert!((determinant - 1.0).abs() < 1e-9);
        let creators: usize = result
            .ir()
            .design
            .features
            .iter()
            .map(|feature| match &feature.definition.operation {
                FeatureOperation::Place(place) => usize::from(place.occurrence == occurrence),
                FeatureOperation::PlaceSet(set) => set
                    .occurrences
                    .iter()
                    .filter(|id| **id == occurrence)
                    .count(),
                FeatureOperation::MirrorComponents(mirror) => mirror
                    .results
                    .iter()
                    .filter(|r| r.occurrence == occurrence)
                    .count(),
                _ => 0,
            })
            .sum();
        assert!(creators <= 1);
        let owners = result
            .ir()
            .model
            .product_definitions
            .iter()
            .flat_map(|definition| &definition.occurrences)
            .filter(|id| **id == occurrence)
            .count();
        assert_eq!(owners, 1);
    }
}

#[test]
fn excluded_seeds_keep_each_result_linked_to_its_seed_and_read_both_modes() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
    let seeds = [
        placed(20, 10, [0.030, 0.0, 0.0]),
        placed(21, 10, [0.010, 0.0, 0.0]),
        placed(22, 10, [0.050, 0.0, 0.0]),
    ];
    let copies = [
        placed(23, 11, [-0.030, 0.0, 0.0]),
        placed(24, 10, [-0.010, 0.0, 0.0]),
    ];
    let externals = [
        Some(seeds[0].copy_external_body(1, 1, [0.0; 3], [1.0, 0.0, 0.0])),
        Some(seeds[1].copy_external_body(0xd, 1, [0.0; 3], [1.0, 0.0, 0.0])),
    ];
    let result = decode(assembly_copy_document(
        &seeds,
        &copies,
        &[22],
        &externals,
        |_| {},
    ));
    let mirror = typed_mirror(&result);
    assert_eq!(mirror.results.len(), 2);
    let Picks::Named(picks) = &mirror.seeds.picks else {
        panic!("expected named seeds")
    };
    let seed_ids: Vec<_> = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let Some(PickContext::Occurrence(path)) = &pick.context else {
                panic!("expected occurrence")
            };
            path.0[0].occurrence.clone()
        })
        .collect();
    assert_eq!(
        seed_ids,
        [
            StepRef::Occurrence(super::super::occurrence_id(20)),
            StepRef::Occurrence(super::super::occurrence_id(21))
        ]
    );
    assert_eq!(
        mirror
            .results
            .iter()
            .map(|r| r.occurrence.clone())
            .collect::<Vec<_>>(),
        [
            super::super::occurrence_id(23),
            super::super::occurrence_id(24)
        ]
    );
    assert_eq!(mirror.results[0].orientation, None);
    assert_eq!(
        mirror.results[1].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::X,
            about: Some(MirrorPivot::Origin)
        })
    );
    assert_eq!(
        mirror
            .native_options
            .get(&cadmpeg_ir::codec_name!("solidedge:excluded-seed-objects")),
        Some(&NativeOption::List(vec![NativeOption::Integer(
            Dimension::Literal(22)
        )]))
    );
    assert_eq!(
        mirror
            .native_options
            .get(&cadmpeg_ir::codec_name!("solidedge:result-23-mode")),
        Some(&NativeOption::text("mirrored"))
    );
    assert_eq!(
        mirror
            .native_options
            .get(&cadmpeg_ir::codec_name!("solidedge:result-24-mode")),
        Some(&NativeOption::text("rotated"))
    );
    assert!(!has_loss(&result, "assembly.copy-operands-pending"));
    assert!(!has_loss(&result, "assembly.copy-assumed"));
    assert_placed_once(
        &result,
        &[
            (20, [30.0, 0.0, 0.0]),
            (21, [10.0, 0.0, 0.0]),
            (22, [50.0, 0.0, 0.0]),
            (23, [-30.0, 0.0, 0.0]),
            (24, [-10.0, 0.0, 0.0]),
        ],
    );
    assert!(validate_neutral(result.ir()).unwrap().is_ok());
}

#[test]
fn an_offset_part_plane_checks_its_point_and_leaves_the_pivot_unstated() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let copies = [placed(21, 10, [-0.036, 0.0, 0.0])];
    let externals = [Some(seeds[0].copy_external_body(
        5,
        3,
        [0.003, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ))];
    let result = decode(assembly_copy_document(
        &seeds,
        &copies,
        &[],
        &externals,
        |_| {},
    ));
    let mirror = typed_mirror(&result);
    assert_eq!(
        mirror.results[0].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::X,
            about: None
        })
    );
    assert_eq!(
        mirror.native_options.get(&cadmpeg_ir::codec_name!(
            "solidedge:result-21-part-plane-point-mm"
        )),
        Some(&NativeOption::Point(
            FinitePoint3::new(Point3::new(3.0, 0.0, 0.0)).unwrap()
        ))
    );
    assert!(has_loss(&result, "assembly.copy-operands-pending"));
    assert!(!has_loss(&result, "assembly.copy-assumed"));
    assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, [-36.0, 0.0, 0.0])]);
}

#[test]
fn a_missing_or_unread_external_reference_infers_the_reversed_axis() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    for (copy, about) in [(-0.030, Some(MirrorPivot::Origin)), (-0.020, None)] {
        let copies = [placed(21, 10, [copy, 0.0, 0.0])];
        for external in [None, Some(vec![0; 8])] {
            let result = decode(assembly_copy_document(
                &seeds,
                &copies,
                &[],
                &[external],
                |_| {},
            ));
            assert_eq!(
                typed_mirror(&result).results[0].orientation,
                Some(MirrorOrientation::SeedAxes {
                    reversed: MirrorReversal::X,
                    about
                })
            );
            assert!(has_loss(&result, "assembly.copy-assumed"));
            assert_eq!(
                has_loss(&result, "assembly.copy-operands-pending"),
                about.is_none()
            );
            assert_placed_once(
                &result,
                &[(20, [30.0, 0.0, 0.0]), (21, [copy * 1000.0, 0.0, 0.0])],
            );
        }
    }
}

#[test]
fn seed_placement_and_result_rotation_disagreements_remain_native() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let rotation = [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0];
    let cases = [
        (
            placed(21, 10, [-0.030, 0.0, 0.0]),
            5,
            rotation,
            [0.030, 0.0, 0.0],
        ),
        (
            placed(21, 10, [-0.030, 0.0, 0.0]),
            5,
            IDENTITY,
            [0.031, 0.0, 0.0],
        ),
    ];
    for (mut copy, flags, turn, stored_seed) in cases {
        copy.rotation = turn;
        let external_seed = placed(20, 10, stored_seed);
        let external = external_seed.copy_external_body(flags, 1, [0.0; 3], [1.0, 0.0, 0.0]);
        let expected = copy.translation.map(|value| value * 1000.0);
        let result = decode(assembly_copy_document(
            &seeds,
            &[copy],
            &[],
            &[Some(external)],
            |_| {},
        ));
        assert!(result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. }
        )));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert!(!has_loss(&result, "assembly.copy-assumed"));
        assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, expected)]);
    }
}

#[test]
fn malformed_excluded_references_and_pair_links_remain_native() {
    let seeds = [
        placed(20, 10, [0.030, 0.0, 0.0]),
        placed(22, 10, [0.050, 0.0, 0.0]),
    ];
    let copies = [placed(21, 10, [-0.030, 0.0, 0.0])];
    let external = seeds[0].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0]);
    let end = 8 + 2 * "Mirror".len();
    for corrupt_at in [end + 32, end + 32 + 36 + 4 + 44 + 32] {
        let result = decode(assembly_copy_document(
            &seeds,
            &copies,
            &[22],
            &[Some(external.clone())],
            |copy| {
                copy[corrupt_at] ^= 1;
            },
        ));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert_placed_once(
            &result,
            &[
                (20, [30.0, 0.0, 0.0]),
                (22, [50.0, 0.0, 0.0]),
                (21, [-30.0, 0.0, 0.0]),
            ],
        );
    }
}

#[test]
fn placements_that_cannot_give_a_reversal_remain_native() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let copies = [placed(21, 10, [-0.030, 0.001, 0.0])];
    let result = decode(assembly_copy_document(
        &seeds,
        &copies,
        &[],
        &[None],
        |_| {},
    ));
    assert!(!result.ir().design.features.iter().any(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::MirrorComponents(_)
    )));
    assert!(has_loss(&result, "assembly.copy-operands-pending"));
    assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, [-30.0, 1.0, 0.0])]);
}

#[test]
fn a_turned_seed_uses_its_own_part_plane_in_the_assembly_frame() {
    let mut seed = placed(20, 10, [0.030, 0.020, 0.0]);
    seed.rotation = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let mut copy = placed(21, 10, [-0.030, 0.020, 0.0]);
    copy.rotation = [0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0];
    let external = seed.copy_external_body(5, 0, [0.0; 3], [0.0, 0.0, 1.0]);
    let result = decode(assembly_copy_document(
        &[seed],
        &[copy],
        &[],
        &[Some(external)],
        |_| {},
    ));
    assert_eq!(
        typed_mirror(&result).results[0].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::Z,
            about: Some(MirrorPivot::Origin)
        })
    );
    assert!(!has_loss(&result, "assembly.copy-operands-pending"));
    assert!(!has_loss(&result, "assembly.copy-assumed"));
    assert_placed_once(
        &result,
        &[(20, [30.0, 20.0, 0.0]), (21, [-30.0, 20.0, 0.0])],
    );
}

#[test]
fn conflicting_part_plane_kinds_and_unrepresentable_normals_remain_native() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let cases = [
        (0, [1.0, 0.0, 0.0], IDENTITY),
        (99, [1.0, 0.0, 0.0], IDENTITY),
        (
            3,
            [0.6, 0.8, 0.0],
            [-0.28, -0.96, 0.0, 0.96, -0.28, 0.0, 0.0, 0.0, 1.0],
        ),
    ];
    for (kind, normal, rotation) in cases {
        let external = seeds[0].copy_external_body(5, kind, [0.0; 3], normal);
        let mut copy = placed(21, 10, [-0.030, 0.0, 0.0]);
        copy.rotation = rotation;
        let result = decode(assembly_copy_document(
            &seeds,
            &[copy],
            &[],
            &[Some(external)],
            |_| {},
        ));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, [-30.0, 0.0, 0.0])]);
    }
}

#[test]
fn duplicate_pair_occurrences_remain_native() {
    let seeds = [
        placed(20, 10, [0.030, 0.0, 0.0]),
        placed(22, 10, [0.010, 0.0, 0.0]),
    ];
    let copies = [
        placed(21, 10, [-0.030, 0.0, 0.0]),
        placed(23, 10, [-0.010, 0.0, 0.0]),
    ];
    let externals = [
        Some(seeds[0].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0])),
        Some(seeds[1].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0])),
    ];
    let entries = 8 + 2 * "Mirror".len() + 32 + 4;
    for (offset, value, repeat) in [
        (entries + 80 + 32, 20, None),
        (entries + 80 + 36, 21, Some(entries + 80 + 44 + 32)),
    ] {
        let result = decode(assembly_copy_document(
            &seeds,
            &copies,
            &[],
            &externals,
            |copy| {
                copy[offset..offset + 4].copy_from_slice(&u32::to_le_bytes(value));
                if let Some(repeat) = repeat {
                    copy[repeat..repeat + 4].copy_from_slice(&u32::to_le_bytes(value));
                }
            },
        ));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert_placed_once(
            &result,
            &[
                (20, [30.0, 0.0, 0.0]),
                (22, [10.0, 0.0, 0.0]),
                (21, [-30.0, 0.0, 0.0]),
                (23, [-10.0, 0.0, 0.0]),
            ],
        );
    }
}

fn asm_plane_body() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0x4101_u32.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend("YZ".encode_utf16().flat_map(u16::to_le_bytes));
    body.extend_from_slice(&[1, 25, 0, 7, 0, 0, 0, 14]);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body
}

#[test]
fn linked_seeds_keep_native_ids_and_read_result_modes_and_exclusions() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
    let seeds = [
        placed(20, 10, [0.030, 0.0, 0.0]),
        placed(21, 10, [0.010, 0.0, 0.0]),
        placed(22, 10, [0.050, 0.0, 0.0]),
    ];
    let copies = [
        placed(23, 11, [-0.030, 0.0, 0.0]),
        placed(24, 10, [-0.010, 0.0, 0.0]),
    ];
    let externals = [
        Some(seeds[0].copy_external_body(1, 1, [0.0; 3], [1.0, 0.0, 0.0])),
        Some(seeds[1].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0])),
    ];
    let result = decode(assembly_copy_document_with_plane(
        &seeds,
        &copies,
        &[22],
        &externals,
        Some(asm_plane_body()),
        |copy| {
            let end = 8 + 2 * "Mirror".len();
            copy[end..end + 4].copy_from_slice(&2_u32.to_le_bytes());
            copy[end + 4..end + 8].copy_from_slice(&600_u32.to_le_bytes());
        },
    ));
    let mirror = typed_mirror(&result);
    let Picks::Named(picks) = &mirror.seeds.picks else {
        panic!("expected named seeds")
    };
    let ids: Vec<_> = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let Some(PickContext::Occurrence(path)) = &pick.context else {
                panic!("expected occurrence")
            };
            let StepRef::Native(name) = &path.0[0].occurrence else {
                panic!("expected native seed")
            };
            name.value.clone()
        })
        .collect();
    assert_eq!(
        ids,
        [
            NativeNameValue::Integers(vec![600, 20]),
            NativeNameValue::Integers(vec![600, 21])
        ]
    );
    assert_eq!(mirror.results[0].orientation, None);
    assert_eq!(
        mirror.results[1].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::X,
            about: Some(MirrorPivot::Origin)
        })
    );
    assert_eq!(
        mirror
            .native_options
            .get(&cadmpeg_ir::codec_name!("solidedge:excluded-seed-objects")),
        Some(&NativeOption::List(vec![NativeOption::Integer(
            Dimension::Literal(22)
        )]))
    );
    assert!(has_loss(&result, "assembly.copy-operands-pending"));
    assert!(!has_loss(&result, "assembly.copy-assumed"));
    assert_placed_once(
        &result,
        &[
            (20, [30.0, 0.0, 0.0]),
            (21, [10.0, 0.0, 0.0]),
            (22, [50.0, 0.0, 0.0]),
            (23, [-30.0, 0.0, 0.0]),
            (24, [-10.0, 0.0, 0.0]),
        ],
    );
    assert!(validate_neutral(result.ir()).unwrap().is_ok());
}

#[test]
fn an_assembly_reference_plane_is_read_and_refuses_a_bad_header_or_frame() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let copies = [placed(21, 10, [-0.030, 0.0, 0.0])];
    let external = seeds[0].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0]);
    let result = decode(assembly_copy_document_with_plane(
        &seeds,
        &copies,
        &[],
        &[Some(external.clone())],
        Some(asm_plane_body()),
        |_| {},
    ));
    assert_eq!(
        typed_mirror(&result).results[0].orientation,
        Some(MirrorOrientation::SeedAxes {
            reversed: MirrorReversal::X,
            about: Some(MirrorPivot::Origin)
        })
    );
    for (offset, bytes) in [
        (0, vec![0; 4]),
        (12, vec![0; 8]),
        (12 + 8 + 24, 2.0_f64.to_le_bytes().to_vec()),
        (12 + 8 + 48, 1.0_f64.to_le_bytes().to_vec()),
    ] {
        let mut plane = asm_plane_body();
        plane[offset..offset + bytes.len()].copy_from_slice(&bytes);
        let result = decode(assembly_copy_document_with_plane(
            &seeds,
            &copies,
            &[],
            &[Some(external.clone())],
            Some(plane),
            |_| {},
        ));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, [-30.0, 0.0, 0.0])]);
    }
}

#[test]
fn a_linked_seed_without_a_readable_reference_remains_native() {
    let seeds = [placed(20, 10, [0.030, 0.0, 0.0])];
    let copies = [placed(21, 10, [-0.030, 0.0, 0.0])];
    for (reference, external) in [
        (600, None),
        (
            999,
            Some(seeds[0].copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0])),
        ),
    ] {
        let result = decode(assembly_copy_document(
            &seeds,
            &copies,
            &[],
            &[external],
            |copy| {
                let end = 8 + 2 * "Mirror".len();
                copy[end..end + 4].copy_from_slice(&2_u32.to_le_bytes());
                copy[end + 4..end + 8].copy_from_slice(&u32::to_le_bytes(reference));
            },
        ));
        assert!(!result.ir().design.features.iter().any(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::MirrorComponents(_)
        )));
        assert!(has_loss(&result, "assembly.copy-operands-pending"));
        assert_placed_once(&result, &[(20, [30.0, 0.0, 0.0]), (21, [-30.0, 0.0, 0.0])]);
    }
}

#[test]
fn an_unread_result_keeps_the_other_result_typed_and_every_occurrence_placed() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::topology::Unstated;

    let seeds = [
        placed(20, 10, [0.030, 0.0, 0.0]),
        placed(22, 10, [0.010, 0.0, 0.0]),
    ];
    let copies = [
        placed(21, 10, [-0.030, 0.0, 0.0]),
        placed(23, 10, [-0.010, 0.0, 0.0]),
    ];
    for linked in [false, true] {
        for bad_index in 0..2 {
            for damage in 0..13 {
                if linked && matches!(damage, 1 | 6 | 10) || !linked && damage == 8 {
                    continue;
                }
                let mut copies = copies
                    .each_ref()
                    .map(|copy| placed(copy.id, copy.site, copy.translation));
                if damage == 9 {
                    copies[bad_index].translation[1] = 0.001;
                }
                let mut externals: Vec<_> = seeds
                    .iter()
                    .map(|seed| Some(seed.copy_external_body(5, 1, [0.0; 3], [1.0, 0.0, 0.0])))
                    .collect();
                let external = externals[bad_index].as_mut().unwrap();
                match damage {
                    0 => external[175 - 8..179 - 8].copy_from_slice(&99_u32.to_le_bytes()),
                    1 => external[56 - 8..60 - 8].copy_from_slice(&1_u32.to_le_bytes()),
                    2 => external[164 - 8..172 - 8].copy_from_slice(&2.0_f64.to_le_bytes()),
                    3 => external[172 - 8] = 0,
                    4 => external[203 - 8..211 - 8].copy_from_slice(&f64::NAN.to_le_bytes()),
                    5 => external[140 - 8..148 - 8].copy_from_slice(&0.031_f64.to_le_bytes()),
                    _ => {}
                }
                let result = decode(assembly_copy_document(
                    &seeds,
                    &copies,
                    &[],
                    &externals,
                    |copy| {
                        let end = 8 + 2 * "Mirror".len();
                        if linked {
                            copy[end..end + 4].copy_from_slice(&2_u32.to_le_bytes());
                            copy[end + 4..end + 8].copy_from_slice(&600_u32.to_le_bytes());
                        }
                        let pair = end + 36 + 80 * bad_index;
                        let (offset, value) = match damage {
                            6 => (pair + 32, 999_u32),
                            7 => (pair + 36, 999_u32),
                            8 => (pair + 40, 999_u32),
                            10 => (pair + 32, copies[bad_index].id),
                            11 => (pair, 0_u32),
                            12 => (pair + 76, 999_u32),
                            _ => return,
                        };
                        copy[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                        if damage == 7 {
                            copy[pair + 76..pair + 80].copy_from_slice(&value.to_le_bytes());
                        }
                    },
                ));
                let mirror = typed_mirror(&result);
                assert_eq!(mirror.results.len(), 1);
                assert_eq!(
                    mirror.results[0].occurrence,
                    super::super::occurrence_id(copies[1 - bad_index].id)
                );
                assert_eq!(
                    mirror
                        .source_settings
                        .get(&cadmpeg_ir::codec_name!("solidedge:native-result-objects")),
                    Some(&NativeOption::List(vec![NativeOption::Integer(
                        Dimension::Literal(i64::from(if damage == 7 {
                            999
                        } else {
                            copies[bad_index].id
                        }))
                    )]))
                );
                let feature = result
                    .ir()
                    .design
                    .features
                    .iter()
                    .find(|feature| {
                        matches!(
                            feature.definition.operation,
                            FeatureOperation::MirrorComponents(_)
                        )
                    })
                    .unwrap();
                assert_eq!(feature.unstated, Some(Unstated::Members));
                assert!(has_loss(&result, "assembly.copy-operands-pending"));
                assert!(!has_loss(&result, "assembly.copy-assumed"));
                assert_placed_once(
                    &result,
                    &[
                        (20, [30.0, 0.0, 0.0]),
                        (22, [10.0, 0.0, 0.0]),
                        (
                            21,
                            [
                                -30.0,
                                if damage == 9 && bad_index == 0 {
                                    1.0
                                } else {
                                    0.0
                                },
                                0.0,
                            ],
                        ),
                        (
                            23,
                            [
                                -10.0,
                                if damage == 9 && bad_index == 1 {
                                    1.0
                                } else {
                                    0.0
                                },
                                0.0,
                            ],
                        ),
                    ],
                );
                assert!(validate_neutral(result.ir()).unwrap().is_ok());
            }
        }
    }
}
