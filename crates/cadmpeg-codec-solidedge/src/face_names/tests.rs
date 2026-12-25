// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::names::{
    Base64Bytes, InstanceIndex, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Fillet, FilletSection, FilletSet, FilletSize, ShellFeature,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::SolidOutput;
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::design::selection::{
    Anchor, Continuity, Members, PickTarget, Picked, Picks, Propagation, RuleTerm, Selection,
    SelectionRule,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::PrimaryRecords;

use super::{sole_stored_body_owner, BodyNames, ProducerLink, ProducerLinks};
use crate::brep;
use crate::features::feature_id;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::monikers::parse_guid_ascii;

fn project(names: &BodyNames, links: &ProducerLinks, ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    super::project(&ctx, names, links, ir, losses).unwrap();
}

fn read_partition(records: &PrimaryRecords<'_>, stream: u32, link_features: bool) -> BodyNames {
    let nodes = brep::index_nodes(records).unwrap();
    super::read_partition(&nodes, stream, link_features)
}

fn pointer(out: &mut Vec<u8>, index: u16) {
    out.extend_from_slice(&index.to_be_bytes());
}

fn integer(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn char_values(out: &mut Vec<u8>, id: u16, kind: u16, text: &[u8]) {
    out.extend_from_slice(&kind.to_be_bytes());
    integer(out, u32::try_from(text.len()).unwrap());
    pointer(out, id);
    out.extend_from_slice(text);
}

fn int_values(out: &mut Vec<u8>, id: u16, value: u32) {
    out.extend_from_slice(&82_u16.to_be_bytes());
    integer(out, 1);
    pointer(out, id);
    integer(out, value);
}

fn attrib_def(out: &mut Vec<u8>, id: u16, key_id: u16) {
    out.extend_from_slice(&80_u16.to_be_bytes());
    integer(out, 2);
    pointer(out, id);
    pointer(out, 1);
    pointer(out, key_id);
    integer(out, 9);
    out.extend_from_slice(&[0; 8]);
    pointer(out, 1);
    out.extend_from_slice(&[1; 14]);
    out.extend_from_slice(&[1, 2]);
}

fn attribute(out: &mut Vec<u8>, id: u16, def_id: u16, owner: u16, fields: &[u16]) {
    out.extend_from_slice(&81_u16.to_be_bytes());
    integer(out, u32::try_from(fields.len()).unwrap());
    pointer(out, id);
    integer(out, 7);
    pointer(out, def_id);
    pointer(out, owner);
    for _ in 0..4 {
        pointer(out, 1);
    }
    for &field in fields {
        pointer(out, field);
    }
}

fn partition_with_face_attrs(
    guid_text: &str,
    extra_guid: Option<(u32, &str)>,
    face_moniker: (u32, u32),
    face_cids: &[u32],
) -> Vec<u8> {
    let mut bytes = crate::test_support::sphere_partition();
    // Strip the 4-byte node terminator `[0, 1, 0, 1]` before appending attributes.
    bytes.truncate(bytes.len() - 4);
    let mut next_id = 30_u16;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };
    let gt_key = alloc();
    char_values(&mut bytes, gt_key, 79, b"MONIKER/GUID_TABLE_ATTRIB");
    let gt_def = alloc();
    attrib_def(&mut bytes, gt_def, gt_key);
    let md_key = alloc();
    char_values(&mut bytes, md_key, 79, b"MONIKER/MONIKER_DATA_ATTRIB");
    let md_def = alloc();
    attrib_def(&mut bytes, md_def, md_key);
    let cid_key = alloc();
    char_values(&mut bytes, cid_key, 79, b"SolidEdge/MNKR_ATTR_CID");
    let cid_def = alloc();
    attrib_def(&mut bytes, cid_def, cid_key);

    // BODY is node 2; FACE is node 4 in `sphere_partition`.
    for (idx, text) in std::iter::once((0_u32, guid_text)).chain(extra_guid) {
        let gval = alloc();
        char_values(&mut bytes, gval, 84, text.as_bytes());
        let se = alloc();
        char_values(&mut bytes, se, 84, b"SE");
        let gi = alloc();
        int_values(&mut bytes, gi, idx);
        let attr = alloc();
        attribute(&mut bytes, attr, gt_def, 2, &[gval, se, gi]);
    }
    let fgi = alloc();
    int_values(&mut bytes, fgi, face_moniker.0);
    let ffi = alloc();
    int_values(&mut bytes, ffi, face_moniker.1);
    let attr = alloc();
    attribute(&mut bytes, attr, md_def, 4, &[fgi, ffi, 1]);
    for &cid in face_cids {
        let val = alloc();
        int_values(&mut bytes, val, cid);
        let attr = alloc();
        attribute(&mut bytes, attr, cid_def, 4, &[val]);
    }
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

fn feature(id: u32, operation: FeatureOperation) -> Feature {
    Feature {
        id: feature_id(id),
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
    }
}

fn edge_moniker_bytes(guid: [u8; 16], side0: (u32, u32), side1: (u32, u32)) -> Vec<u8> {
    let mut out = vec![0x02, 0x93, 0x42, 0x02];
    out.extend(1_u32.to_le_bytes());
    out.extend([0xff; 4]);
    out.push(0x02);
    out.extend(1_u32.to_le_bytes());
    out.extend(guid);
    for (gi, fi) in [side0, side1] {
        out.extend(1_u32.to_le_bytes());
        out.extend(gi.to_le_bytes());
        out.extend(fi.to_le_bytes());
    }
    out
}

fn face_moniker_bytes(guid: [u8; 16], pair: (u32, u32)) -> Vec<u8> {
    let mut out = vec![0x01, 0x93, 0x42, 0x02];
    out.extend(1_u32.to_le_bytes());
    out.extend([0xff; 4]);
    out.push(0x02);
    out.extend(1_u32.to_le_bytes());
    out.extend(guid);
    out.extend(1_u32.to_le_bytes());
    out.extend(pair.0.to_le_bytes());
    out.extend(pair.1.to_le_bytes());
    out
}

fn bare_ir(faces: &[u32], features: Vec<Feature>, rollback: Rollback) -> CadIr {
    let mut ir = CadIr::empty();
    for &node in faces {
        ir.geometry.faces.push(Face {
            id: brep::face_id(0, node),
            shell: brep::shell_id(0, 3),
            surface: brep::surface_id(0, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let members: Vec<_> = features
        .iter()
        .map(|f| Member::Feature(f.id.clone()))
        .collect();
    ir.design.containers.push(Container::Ordered {
        id: ContainerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
            cadmpeg_ir::identity_key!("timeline"),
        )),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(rollback),
        placement: None,
    });
    ir.design.features = features;
    ir
}

fn native_bytes_pick(bytes: Vec<u8>) -> Picked {
    Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Bytes(Base64Bytes(bytes)),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn fillet_with_pick(id: u32, pick: Picked) -> Feature {
    feature(
        id,
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: Selection {
                    at: Anchor::Input,
                    picks: Picks::Named(Members::new(vec![pick]).unwrap()),
                    native: None,
                },
                section: FilletSection {
                    size: Some(FilletSize::Radius(
                        cadmpeg_ir::design::dimension::Dimension::Literal(
                            cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
                        ),
                    )),
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: BlendControls::default(),
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    )
}

#[test]
fn face_names_read_guid_table_monikers_and_producer_cids_for_single_and_merged_faces() {
    let guid_text = "11223344-5566-7788-99aa-bbccddeeff00";
    let bytes = partition_with_face_attrs(guid_text, None, (0, 7), &[101, 102]);
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let mut names = BodyNames::default();
    names.extend(read_partition(&records, 0, true));

    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            feature(102, FeatureOperation::unresolved(OperationFamily::Fillet)),
        ],
        Rollback::End,
    );
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);
    assert!(losses.is_empty());

    let entry = &ir.design.names.entries()[&EntityRef::Face(brep::face_id(0, 4))];
    assert_eq!(
        entry.native.as_ref().unwrap().value,
        NativeNameValue::Text(
            cadmpeg_core::text::NonBlankString::new(format!("{guid_text}:7")).unwrap()
        )
    );
    assert_eq!(
        entry.name,
        Some(TopoName::Merged {
            feature: None,
            from: BTreeSet::from([
                TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature_id(101),
                    role: None,
                    generator: None,
                    index: None,
                },
                TopoName::Blend {
                    feature: feature_id(102),
                    between: Vec::new(),
                    index: None,
                },
            ]),
        })
    );
}

#[test]
fn conflicting_guid_table_index_drops_moniker_and_embedded_skips_feature_link() {
    let g0 = "11223344-5566-7788-99aa-bbccddeeff00";
    let g1 = "00112233-4455-6677-8899-aabbccddeeff";
    let conflict = partition_with_face_attrs(g0, Some((0, g1)), (0, 5), &[101]);
    let records = PrimaryRecords::read(&conflict).unwrap().unwrap();
    let mut names = BodyNames::default();
    names.extend(read_partition(&records, 0, true));
    let mut ir = bare_ir(
        &[4],
        vec![feature(
            101,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        )],
        Rollback::End,
    );
    project(&names, &ProducerLinks::default(), &mut ir, &mut Vec::new());
    let entry = &ir.design.names.entries()[&EntityRef::Face(brep::face_id(0, 4))];
    assert!(entry.native.is_none());
    assert!(entry.name.is_some());

    // Embedded documents emit native monikers without linking to root features.
    let emb = partition_with_face_attrs(g0, None, (0, 5), &[101]);
    let emb_records = PrimaryRecords::read(&emb).unwrap().unwrap();
    let mut emb_names = BodyNames::default();
    emb_names.extend(read_partition(&emb_records, 0, false));
    let mut emb_ir = bare_ir(
        &[4],
        vec![feature(
            101,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        )],
        Rollback::End,
    );
    project(
        &emb_names,
        &ProducerLinks::default(),
        &mut emb_ir,
        &mut Vec::new(),
    );
    let emb_entry = &emb_ir.design.names.entries()[&EntityRef::Face(brep::face_id(0, 4))];
    assert!(emb_entry.native.is_some());
    assert!(emb_entry.name.is_none());

    let mut emb_losses = Vec::new();
    project(
        &emb_names,
        &ProducerLinks::default(),
        &mut emb_ir,
        &mut emb_losses,
    );
    assert_eq!(emb_losses.len(), 1);
    assert_eq!(
        emb_losses[0].code,
        SolidEdgeLossCode::FaceProducerUnlinked.note("").code
    );
}

#[test]
fn rolled_back_producer_omits_structured_name() {
    let g0 = "11223344-5566-7788-99aa-bbccddeeff00";
    let bytes = partition_with_face_attrs(g0, None, (0, 2), &[101, 102]);
    let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let mut names = BodyNames::default();
    names.extend(read_partition(&records, 0, true));
    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            feature(102, FeatureOperation::unresolved(OperationFamily::Extrude)),
        ],
        Rollback::Before(Member::Feature(feature_id(102))),
    );
    project(&names, &ProducerLinks::default(), &mut ir, &mut Vec::new());
    let entry = &ir.design.names.entries()[&EntityRef::Face(brep::face_id(0, 4))];
    assert!(entry.native.is_some());
    assert!(entry.name.is_none());
}

#[test]
fn bounded_edge_picks_handle_two_one_zero_and_later_faces() {
    let g0 = "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed";
    let guid = parse_guid_ascii(g0.as_bytes()).unwrap();
    let mut names = BodyNames::default();
    for (stream, face_idx, cid) in [
        (0_u32, 1_u32, 101_u32),
        (1_u32, 2_u32, 102_u32),
        (2_u32, 3_u32, 101_u32),
        (3_u32, 4_u32, 102_u32),
    ] {
        let raw = partition_with_face_attrs(g0, None, (0, face_idx), &[cid]);
        let records = PrimaryRecords::read(&raw).unwrap().unwrap();
        names.extend(read_partition(&records, stream, true));
    }
    let f1 = brep::face_id(0, 4);
    let f2 = brep::face_id(1, 4);
    let f3 = brep::face_id(2, 4);
    let f4 = brep::face_id(3, 4);
    let mut ir = CadIr::empty();
    for (id, shell) in [(f1, 3), (f2, 3), (f3, 3), (f4, 3)] {
        ir.geometry.faces.push(Face {
            id,
            shell: brep::shell_id(0, shell),
            surface: brep::surface_id(0, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let features = vec![
        feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
        feature(102, FeatureOperation::unresolved(OperationFamily::Extrude)),
        fillet_with_pick(
            201,
            native_bytes_pick(edge_moniker_bytes(guid, (0, 1), (0, 2))),
        ),
        fillet_with_pick(
            202,
            native_bytes_pick(edge_moniker_bytes(guid, (0, 1), (0, 99))),
        ),
        fillet_with_pick(
            203,
            native_bytes_pick(edge_moniker_bytes(guid, (0, 88), (0, 99))),
        ),
        fillet_with_pick(
            204,
            native_bytes_pick(edge_moniker_bytes(guid, (0, 1), (0, 3))),
        ),
        feature(300, FeatureOperation::unresolved(OperationFamily::Extrude)),
    ];
    let members: Vec<_> = features
        .iter()
        .map(|f| Member::Feature(f.id.clone()))
        .collect();
    ir.design.containers.push(Container::Ordered {
        id: ContainerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
            cadmpeg_ir::identity_key!("timeline"),
        )),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.features = features;
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);

    let pick_of = |fid: u32| -> &Picked {
        let f = ir
            .design
            .features
            .iter()
            .find(|f| f.id == feature_id(fid))
            .unwrap();
        let FeatureOperation::Fillet(fillet) = &f.definition.operation else {
            panic!("expected fillet");
        };
        let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
            panic!("expected edges");
        };
        let Picks::Named(members) = &edges.picks else {
            panic!("expected named picks");
        };
        &members.as_slice()[0]
    };
    let n1 = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(101),
        role: None,
        generator: None,
        index: None,
    };
    let n2 = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(102),
        role: None,
        generator: None,
        index: None,
    };
    assert_eq!(
        pick_of(201).target,
        PickTarget::Entity(TopoName::Bounded {
            faces: BTreeSet::from([n1, n2]),
            ends: BTreeSet::new(),
            index: None,
        })
    );
    assert!(pick_of(201).resolved.is_none());
    assert!(pick_of(201).native.is_some());
    assert!(matches!(pick_of(202).target, PickTarget::Native { .. }));
    assert!(pick_of(202).native.is_some());
    assert!(matches!(pick_of(203).target, PickTarget::Native { .. }));
    assert!(matches!(pick_of(204).target, PickTarget::Native { .. }));
    assert!(pick_of(204).native.is_some());
    let codes: Vec<_> = losses.iter().map(|loss| loss.code.local_code()).collect();
    assert_eq!(
        codes,
        vec!["feature.pick-face-missing", "feature.pick-name-ambiguous"]
    );
}

#[test]
fn face_picks_resolve_extrude_limit_and_ignore_removed_shell_face_loss() {
    let g0 = "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed";
    let guid = parse_guid_ascii(g0.as_bytes()).unwrap();
    let raw = partition_with_face_attrs(g0, None, (0, 3), &[101]);
    let records = PrimaryRecords::read(&raw).unwrap().unwrap();
    let mut names = BodyNames::default();
    names.extend(read_partition(&records, 0, true));

    let f_hit = feature(
        201,
        FeatureOperation::Extrude(Box::new(Extrude {
            profile: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            loops: None,
            direction: None,
            origin: None,
            span: Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::ToGeometry {
                    target: Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(
                            Members::new(vec![native_bytes_pick(face_moniker_bytes(guid, (0, 3)))])
                                .unwrap(),
                        ),
                        native: None,
                    },
                    offset: None,
                    extend: None,
                    far: None,
                }),
            }),
            draft: None,
            fit: None,
            outside: None,
            sheet_cut: None,
            output: SolidOutput {
                body: None,
                boolean: None,
            },
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    );
    let f_shell = feature(
        202,
        FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: None,
            removed: Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![native_bytes_pick(face_moniker_bytes(guid, (0, 99)))])
                        .unwrap(),
                ),
                native: None,
            },
            thickness: None,
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    );
    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            f_hit,
            f_shell,
        ],
        Rollback::End,
    );
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);
    assert!(losses.is_empty());

    let FeatureOperation::Extrude(ext) = &ir.design.features[1].definition.operation else {
        panic!("expected extrude");
    };
    let Some(Span::Between { end, .. }) = &ext.span else {
        panic!("expected between");
    };
    let Limit::ToGeometry { target, .. } = end.as_ref() else {
        panic!("expected to geometry");
    };
    let Picks::Named(members) = &target.picks else {
        panic!("expected named");
    };
    assert_eq!(
        members.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            feature: feature_id(101),
            role: None,
            generator: None,
            index: None,
        })
    );
}

#[test]
fn group_producer_links_name_carriers_instances_nested_copies_and_merged_faces() {
    let g0 = "11223344-5566-7788-99aa-bbccddeeff00";
    let mut names = BodyNames::default();
    for (stream, cids) in [
        (0_u32, &[501_u32][..]),
        (1, &[502]),
        (2, &[503]),
        (3, &[101, 504]),
        (4, &[505]),
    ] {
        let raw = partition_with_face_attrs(g0, None, (0, stream + 1), cids);
        let records = PrimaryRecords::read(&raw).unwrap().unwrap();
        names.extend(read_partition(&records, stream, true));
    }
    let mut links = ProducerLinks::default();
    // Fast pattern / body pattern carrier -> Generated(group).
    links.insert(
        501,
        ProducerLink::GroupFeature {
            group: feature_id(201),
        },
    );
    // Smart pattern copy -> Instance(group, [2], Generated(seed)).
    let seed_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(101),
        role: None,
        generator: None,
        index: None,
    };
    let copy1 = TopoName::Instance {
        feature: feature_id(202),
        instance: InstanceIndex(vec![2]),
        of: Box::new(seed_name.clone()),
    };
    links.insert(
        502,
        ProducerLink::Instance {
            group: feature_id(202),
            instance: InstanceIndex(vec![2]),
            of: Box::new(seed_name.clone()),
        },
    );
    // Mirror of earlier smart pattern copy -> nested Instance.
    links.insert(
        503,
        ProducerLink::Instance {
            group: feature_id(203),
            instance: InstanceIndex(vec![1]),
            of: Box::new(copy1.clone()),
        },
    );
    // Mirror copy merged with timeline feature 101.
    links.insert(
        504,
        ProducerLink::Instance {
            group: feature_id(203),
            instance: InstanceIndex(vec![1]),
            of: Box::new(seed_name.clone()),
        },
    );
    // 505 has no known group link and stays unlinked.

    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            feature(201, FeatureOperation::unresolved(OperationFamily::Pattern)),
            feature(202, FeatureOperation::unresolved(OperationFamily::Pattern)),
            feature(203, FeatureOperation::unresolved(OperationFamily::Pattern)),
        ],
        Rollback::End,
    );
    ir.geometry.faces.clear();
    for stream in 0..5_u32 {
        ir.geometry.faces.push(Face {
            id: brep::face_id(stream, 4),
            shell: brep::shell_id(stream, 3),
            surface: brep::surface_id(stream, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let mut losses = Vec::new();
    project(&names, &links, &mut ir, &mut losses);

    let name_of = |stream: u32| -> Option<TopoName> {
        ir.design
            .names
            .entries()
            .get(&EntityRef::Face(brep::face_id(stream, 4)))
            .and_then(|entry| entry.name.clone())
    };
    assert_eq!(
        name_of(0),
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: feature_id(201),
            role: None,
            generator: None,
            index: None,
        })
    );
    assert_eq!(name_of(1), Some(copy1.clone()));
    assert_eq!(
        name_of(2),
        Some(TopoName::Instance {
            feature: feature_id(203),
            instance: InstanceIndex(vec![1]),
            of: Box::new(copy1),
        })
    );
    assert_eq!(
        name_of(3),
        Some(TopoName::Merged {
            feature: None,
            from: BTreeSet::from([
                seed_name.clone(),
                TopoName::Instance {
                    feature: feature_id(203),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(seed_name),
                },
            ]),
        })
    );
    assert_eq!(name_of(4), None);
    assert_eq!(losses.len(), 2);
    assert_eq!(
        losses[0].code,
        SolidEdgeLossCode::FaceProducerUnlinked.note("").code
    );
    assert!(losses[0].message.starts_with("1 surviving face(s)"));
    assert_eq!(
        losses[1].code,
        SolidEdgeLossCode::FacePatternCopyUnstated.note("").code
    );
    assert!(losses[1]
        .message
        .starts_with("1 surviving face(s) across 1 pattern or mirror feature(s)"));

    // Rolling back before 202 blocks nested copy 503 because its ancestor lies at/after cutoff.
    let mut rolled = ir.clone();
    if let Container::Ordered { rollback, .. } = &mut rolled.design.containers[0] {
        *rollback = Some(Rollback::Before(Member::Feature(feature_id(202))));
    }
    rolled.design.names = cadmpeg_ir::design::names::NameTable::default();
    project(&names, &links, &mut rolled, &mut Vec::new());
    assert!(rolled
        .design
        .names
        .entries()
        .get(&EntityRef::Face(brep::face_id(2, 4)))
        .is_none_or(|entry| entry.name.is_none()));
}

#[test]
fn producer_links_clear_conflicting_group_claims() {
    let mut links = ProducerLinks::default();
    links.insert(
        700,
        ProducerLink::GroupFeature {
            group: feature_id(10),
        },
    );
    assert!(links.get(700).is_some());
    links.insert(
        700,
        ProducerLink::GroupFeature {
            group: feature_id(20),
        },
    );
    assert!(links.get(700).is_none());
    links.insert(
        700,
        ProducerLink::GroupFeature {
            group: feature_id(10),
        },
    );
    assert!(links.get(700).is_none());
}

#[test]
fn rule_seed_edge_monikers_resolve_to_bounded_names_and_keep_resolved_witnesses() {
    let g0 = "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed";
    let guid = parse_guid_ascii(g0.as_bytes()).unwrap();
    let mut names = BodyNames::default();
    for (stream, face_idx, cid) in [(0_u32, 1_u32, 101_u32), (1_u32, 2_u32, 102_u32)] {
        let raw = partition_with_face_attrs(g0, None, (0, face_idx), &[cid]);
        let records = PrimaryRecords::read(&raw).unwrap().unwrap();
        names.extend(read_partition(&records, stream, true));
    }
    let witness_pick = Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: None,
        domain: None,
        witness: Some(cadmpeg_ir::design::selection::Witness {
            point: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                1.0, 2.0, 3.0,
            )),
            direction: None,
            endpoints: None,
            frame: None,
            curves: Vec::new(),
            surface: None,
            body: None,
        }),
        resolved: None,
        resolution: None,
    };
    let fillet = feature(
        201,
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: Selection {
                    at: Anchor::Input,
                    picks: Picks::Rule {
                        terms: vec![RuleTerm {
                            rule: SelectionRule::Explicit,
                            seeds: Members::new(vec![native_bytes_pick(edge_moniker_bytes(
                                guid,
                                (0, 1),
                                (0, 2),
                            ))])
                            .unwrap(),
                            propagation: Some(Propagation::Connected {
                                continuity: Some(Continuity::G1),
                                angle: None,
                                gap: None,
                            }),
                        }],
                        excluded: Vec::new(),
                        resolved: Some(Members::new(vec![witness_pick.clone()]).unwrap()),
                    },
                    native: None,
                },
                section: FilletSection {
                    size: Some(FilletSize::Radius(
                        cadmpeg_ir::design::dimension::Dimension::Literal(
                            cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
                        ),
                    )),
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: BlendControls::default(),
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    );
    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            feature(102, FeatureOperation::unresolved(OperationFamily::Extrude)),
            fillet,
        ],
        Rollback::End,
    );
    ir.geometry.faces.clear();
    for stream in [0_u32, 1_u32] {
        ir.geometry.faces.push(Face {
            id: brep::face_id(stream, 4),
            shell: brep::shell_id(0, 3),
            surface: brep::surface_id(0, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);
    let FeatureOperation::Fillet(f) = &ir.design.features[2].definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { edges, .. } = &f.sets[0] else {
        panic!("expected edges");
    };
    let Picks::Rule {
        terms, resolved, ..
    } = &edges.picks
    else {
        panic!("expected rule picks");
    };
    assert_eq!(
        terms[0].seeds.as_slice()[0].target,
        PickTarget::Entity(TopoName::Bounded {
            faces: BTreeSet::from([
                TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature_id(101),
                    role: None,
                    generator: None,
                    index: None,
                },
                TopoName::Generated {
                    kind: NameKind::Face,
                    feature: feature_id(102),
                    role: None,
                    generator: None,
                    index: None,
                },
            ]),
            ends: BTreeSet::new(),
            index: None,
        })
    );
    assert_eq!(resolved.as_ref().unwrap().as_slice(), &[witness_pick]);
    assert!(losses.is_empty());
}

#[test]
fn sole_stored_body_links_face_set_cids_and_keeps_other_cids_unlinked() {
    use cadmpeg_ir::design::feature::StoredOrigin;
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Shell};

    let g0 = "33445566-7788-99aa-bbcc-ddeeff001122";
    let mut names = BodyNames::default();
    for (stream, cids) in [(0_u32, &[5001_u32][..]), (1, &[5001, 6001]), (2, &[5001])] {
        let raw = partition_with_face_attrs(g0, None, (0, stream + 1), cids);
        let records = PrimaryRecords::read(&raw).unwrap().unwrap();
        names.extend(read_partition(&records, stream, true));
    }
    let mut links = ProducerLinks::default();
    links.insert_face_set(5001);

    let body0 = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "body"),
        0,
    );
    let body1 = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "body"),
        1,
    );
    let stored_feat = feature(
        101,
        FeatureOperation::Stored {
            bodies: Some(vec![body0.clone()]),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        },
    );
    let mut ir = bare_ir(&[4], vec![stored_feat], Rollback::End);
    ir.geometry.bodies.push(Body {
        id: body0.clone(),
        kind: BodyKind::Solid,
        name: None,
        color: None,
        transform: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.bodies.push(Body {
        id: body1.clone(),
        kind: BodyKind::Solid,
        name: None,
        color: None,
        transform: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.regions.push(Region::new(
        brep::region_id(0, 1),
        body0,
        vec![brep::shell_id(0, 3)],
    ));
    ir.geometry.regions.push(Region::new(
        brep::region_id(2, 1),
        body1,
        vec![brep::shell_id(2, 3)],
    ));
    ir.geometry.shells.push(Shell {
        id: brep::shell_id(0, 3),
        region: brep::region_id(0, 1),
        members: Vec::new(),
        unstated: None,
    });
    ir.geometry.shells.push(Shell {
        id: brep::shell_id(2, 3),
        region: brep::region_id(2, 1),
        members: Vec::new(),
        unstated: None,
    });
    ir.geometry.faces.clear();
    for (stream, shell_stream) in [(0_u32, 0_u32), (1, 0), (2, 2)] {
        ir.geometry.faces.push(Face {
            id: brep::face_id(stream, 4),
            shell: brep::shell_id(shell_stream, 3),
            surface: brep::surface_id(stream, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let mut losses = Vec::new();
    project(&names, &links, &mut ir, &mut losses);
    let name_of = |stream: u32| {
        ir.design
            .names
            .entries()
            .get(&EntityRef::Face(brep::face_id(stream, 4)))
            .and_then(|entry| entry.name.clone())
    };
    assert_eq!(
        name_of(0),
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: feature_id(101),
            role: None,
            generator: None,
            index: None,
        })
    );
    assert_eq!(name_of(1), None);
    assert_eq!(name_of(2), None);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.starts_with("2 surviving face(s)"));

    let mut round = fillet_with_pick(102, Picked::new(PickTarget::Native { within: None }));
    for (suppressed, owned) in [(true, true), (false, false)] {
        round.suppressed = Some(cadmpeg_ir::design::dimension::Dimension::Literal(
            suppressed,
        ));
        ir.design.features.truncate(1);
        ir.design.features.push(round.clone());
        assert_eq!(sole_stored_body_owner(&ir).is_some(), owned);
    }
}

#[test]
fn unstated_pattern_copy_loss_reports_generated_pattern_faces_once_and_skips_instances() {
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};

    let g0 = "33445566-7788-99aa-bbcc-ddeeff001122";
    let make_pattern_feat = |id: u32| {
        feature(
            id,
            FeatureOperation::Pattern(Box::new(Pattern {
                seeds: PatternSeeds::Features {
                    features: crate::extents::input_selection(
                        std::iter::once(PickTarget::FeatureResult(feature_id(10))),
                        "valid seed",
                    )
                    .unwrap(),
                    method: None,
                },
                layout: PatternLayout::Mirror(MirrorLayout {
                    plane: cadmpeg_ir::design::construction::Construction::default(),
                    stitch_tolerance: None,
                }),
                instances: PatternInstances::Implicit(Vec::new()),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        )
    };

    let mut names = BodyNames::default();
    for (stream, cids) in [
        (0_u32, &[10_u32][..]),
        (1, &[50]),
        (2, &[51]),
        (3, &[10, 52]),
        (4, &[53]),
    ] {
        let raw = partition_with_face_attrs(g0, None, (0, stream + 1), cids);
        let records = PrimaryRecords::read(&raw).unwrap().unwrap();
        names.extend(read_partition(&records, stream, true));
    }
    let mut links = ProducerLinks::default();
    // 50: Instance over non-pattern seed 10 (copy known, must not trigger loss).
    links.insert(
        50,
        ProducerLink::Instance {
            group: feature_id(20),
            instance: InstanceIndex(vec![1]),
            of: Box::new(TopoName::Generated {
                kind: NameKind::Face,
                feature: feature_id(10),
                role: None,
                generator: None,
                index: None,
            }),
        },
    );
    // 51: Generated for pattern feature 20 (copy unknown).
    links.insert(
        51,
        ProducerLink::GroupFeature {
            group: feature_id(20),
        },
    );
    // 52: Generated for unresolved pattern feature 21, merged with 10.
    links.insert(
        52,
        ProducerLink::GroupFeature {
            group: feature_id(21),
        },
    );
    // 53: Instance of mirror 20 wrapping Generated for pattern 21.
    links.insert(
        53,
        ProducerLink::Instance {
            group: feature_id(20),
            instance: InstanceIndex(vec![1]),
            of: Box::new(TopoName::Generated {
                kind: NameKind::Face,
                feature: feature_id(21),
                role: None,
                generator: None,
                index: None,
            }),
        },
    );

    let mut ir = bare_ir(
        &[],
        vec![
            feature(10, FeatureOperation::unresolved(OperationFamily::Extrude)),
            make_pattern_feat(20),
            feature(21, FeatureOperation::unresolved(OperationFamily::Pattern)),
        ],
        Rollback::End,
    );
    for stream in 0_u32..5 {
        ir.geometry.faces.push(Face {
            id: brep::face_id(stream, 4),
            shell: brep::shell_id(0, 3),
            surface: brep::surface_id(stream, 5),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let mut losses = Vec::new();
    project(&names, &links, &mut ir, &mut losses);
    let pattern_losses: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "face.pattern-copy-unstated")
        .collect();
    assert_eq!(pattern_losses.len(), 1);
    assert!(
        pattern_losses[0]
            .message
            .starts_with("3 surviving face(s) across 2 pattern or mirror feature(s)"),
        "{}",
        pattern_losses[0].message
    );

    // When every pattern face identifies its copy and seed, emit no summary loss.
    let mut clean_names = BodyNames::default();
    let raw = partition_with_face_attrs(g0, None, (0, 1), &[50]);
    let records = PrimaryRecords::read(&raw).unwrap().unwrap();
    clean_names.extend(read_partition(&records, 0, true));
    let mut clean_ir = bare_ir(
        &[4],
        vec![
            feature(10, FeatureOperation::unresolved(OperationFamily::Extrude)),
            make_pattern_feat(20),
        ],
        Rollback::End,
    );
    let mut clean_losses = Vec::new();
    project(&clean_names, &links, &mut clean_ir, &mut clean_losses);
    assert!(clean_losses.is_empty(), "{clean_losses:?}");
}

#[test]
fn unresolved_surviving_face_and_edge_picks_report_feature_pick_unresolved() {
    let guid_text = "{00000001-0000-0000-0000-000000000001}";
    let g0 = parse_guid_ascii(guid_text.as_bytes()).unwrap();
    let raw = partition_with_face_attrs(guid_text, None, (0, 1), &[99]);
    let records = PrimaryRecords::read(&raw).unwrap().unwrap();
    let names = read_partition(&records, 0, true);
    let face_pick = native_bytes_pick(face_moniker_bytes(g0, (0, 1)));
    let fillet = fillet_with_pick(
        10,
        native_bytes_pick(edge_moniker_bytes(g0, (0, 1), (0, 1))),
    );
    let extrude = feature(
        11,
        FeatureOperation::Extrude(Box::new(Extrude {
            profile: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            loops: None,
            direction: None,
            origin: None,
            span: Some(Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::ToGeometry {
                    target: Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(Members::new(vec![face_pick]).unwrap()),
                        native: None,
                    },
                    offset: None,
                    extend: None,
                    far: None,
                }),
            }),
            draft: None,
            fit: None,
            outside: None,
            sheet_cut: None,
            output: SolidOutput {
                body: None,
                boolean: None,
            },
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    );
    let mut ir = bare_ir(&[4], vec![fillet, extrude], Rollback::End);
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);
    let unresolved: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.pick-unresolved")
        .collect();
    assert_eq!(unresolved.len(), 1, "{losses:?}");
    assert!(
        unresolved[0].message.starts_with("2 pick(s)"),
        "{}",
        unresolved[0].message
    );
}

#[test]
fn moniker_picks_of_every_operation_resolve_and_deleted_faces_are_not_missing() {
    use cadmpeg_ir::design::ops::body::DeleteFaces;
    use cadmpeg_ir::design::ops::surface::UnsewFaces;

    let g0 = "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed";
    let guid = parse_guid_ascii(g0.as_bytes()).unwrap();
    let raw = partition_with_face_attrs(g0, None, (0, 3), &[101]);
    let names = read_partition(&PrimaryRecords::read(&raw).unwrap().unwrap(), 0, true);
    let faces = |picks: Vec<Picked>| Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).unwrap()),
        native: None,
    };
    let kept = native_bytes_pick(face_moniker_bytes(guid, (0, 3)));
    let gone = native_bytes_pick(face_moniker_bytes(guid, (0, 99)));
    let owned = Picked {
        target: PickTarget::Native {
            within: Some(cadmpeg_ir::design::selection::NativeOwner::Feature(
                feature_id(101),
            )),
        },
        ..kept.clone()
    };
    let unsew = |id, picks| {
        feature(
            id,
            FeatureOperation::UnsewFaces(Box::new(UnsewFaces {
                faces: faces(picks),
                native_options: std::collections::BTreeMap::default(),
                source_settings: std::collections::BTreeMap::default(),
            })),
        )
    };
    let deleted = feature(
        203,
        FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
            faces: faces(vec![gone.clone()]),
            heal: None,
            native_options: std::collections::BTreeMap::default(),
            source_settings: std::collections::BTreeMap::default(),
        })),
    );
    let mut ir = bare_ir(
        &[4],
        vec![
            feature(101, FeatureOperation::unresolved(OperationFamily::Extrude)),
            unsew(201, vec![kept, owned]),
            unsew(202, vec![gone]),
            deleted,
        ],
        Rollback::End,
    );
    let mut losses = Vec::new();
    project(&names, &ProducerLinks::default(), &mut ir, &mut losses);

    let FeatureOperation::UnsewFaces(unsew) = &ir.design.features[1].definition.operation else {
        panic!("expected unsew");
    };
    let Picks::Named(picks) = &unsew.faces.picks else {
        panic!("expected named picks");
    };
    let named = picks
        .as_slice()
        .iter()
        .filter(|pick| matches!(pick.target, PickTarget::Entity(TopoName::Generated { .. })))
        .count();
    assert_eq!((picks.as_slice().len(), named), (2, 1));
    let [loss] = losses.as_slice() else {
        panic!("{losses:?}");
    };
    assert_eq!(loss.code.local_code(), "feature.pick-face-missing");
    assert!(loss.message.starts_with("1 pick(s)"), "{}", loss.message);
}
