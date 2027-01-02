// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
use cadmpeg_ir::ids::{BodyId, MassPropertiesId, ProductDefinitionId};
use cadmpeg_ir::physics::{MassProperties, PhysicsTarget};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::CadIr;

use super::*;
use crate::container::open as open_container;
use crate::container::DocStreams;
use crate::psm::TypeTable;
use crate::test_support::document as build_cfb;

fn build_typetable(classes: &[&str]) -> Vec<u8> {
    let mut sec1 = Vec::new();
    for (idx, name) in classes.iter().enumerate() {
        let mut guid = [0u8; 16];
        guid[0] = u8::try_from(idx).unwrap();
        sec1.extend_from_slice(&guid);
        sec1.extend_from_slice(&(u32::try_from(idx).unwrap()).to_le_bytes());
        sec1.extend_from_slice(&1u16.to_le_bytes());
        sec1.extend_from_slice(&0xFFFFu16.to_le_bytes());
        sec1.extend_from_slice(&0u32.to_le_bytes());
        let bytes = name.as_bytes();
        sec1.extend_from_slice(&(u16::try_from(bytes.len() + 1).unwrap()).to_le_bytes());
        sec1.extend_from_slice(bytes);
        sec1.push(0);
        sec1.extend_from_slice(&0u16.to_le_bytes());
    }
    let mut out = Vec::new();
    let push_hdr = |buf: &mut Vec<u8>, count: u16| {
        buf.extend_from_slice(b"ePyT");
        buf.extend_from_slice(&[0u8; 6]);
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&[0u8; 4]);
    };
    push_hdr(&mut out, u16::try_from(classes.len()).unwrap());
    out.extend_from_slice(&sec1);
    push_hdr(&mut out, 0);
    out
}

fn build_cluster_and_map(cid: u32, objs: &[(u32, u16, Vec<u8>)]) -> (Vec<u8>, Vec<u8>) {
    let mut cluster = Vec::new();
    cluster.extend_from_slice(&0x6C90_F544u32.to_le_bytes());
    cluster.extend_from_slice(&(u32::try_from(objs.len()).unwrap()).to_le_bytes());

    let mut sm = Vec::new();
    sm.extend_from_slice(b"sseg");
    sm.extend_from_slice(&(u16::try_from(objs.len()).unwrap()).to_le_bytes());
    sm.extend_from_slice(&0u16.to_le_bytes());
    sm.extend_from_slice(&0u16.to_le_bytes());
    sm.extend_from_slice(&0u16.to_le_bytes());

    for &(oid, form, ref body) in objs {
        let offset = u32::try_from(cluster.len()).unwrap();
        cluster.extend_from_slice(&0x5151u16.to_le_bytes());
        cluster.extend_from_slice(&form.to_le_bytes());
        cluster.extend_from_slice(&oid.to_le_bytes());
        cluster.extend_from_slice(body);

        sm.extend_from_slice(&16u16.to_le_bytes());
        sm.extend_from_slice(&offset.to_le_bytes());
        sm.extend_from_slice(&oid.to_le_bytes());
        sm.extend_from_slice(&(form << 6).to_le_bytes());
        sm.extend_from_slice(&0u16.to_le_bytes());
        sm.extend_from_slice(&0u16.to_le_bytes());
        sm.extend_from_slice(&0x2000u16.to_le_bytes());
    }
    let _ = cid;
    (cluster, sm)
}

fn build_clustertable(entries: &[(&str, &[u32])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"clst");
    out.extend_from_slice(&(u32::try_from(entries.len()).unwrap()).to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    for (idx, (name, cids)) in entries.iter().enumerate() {
        let mut utf16 = Vec::new();
        for unit in name.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        utf16.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(u32::try_from(utf16.len()).unwrap()).to_le_bytes());
        out.push(1);
        out.extend_from_slice(&(u16::try_from(idx).unwrap()).to_le_bytes());
        out.extend_from_slice(&(u32::try_from(cids.len()).unwrap()).to_le_bytes());
        for &cid in *cids {
            out.extend_from_slice(&cid.to_le_bytes());
        }
        out.extend_from_slice(&utf16);
    }
    out
}

fn attr_obj_body(owner: u32, set_index: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&owner.to_le_bytes());
    out.extend_from_slice(&set_index.to_le_bytes());
    out.extend_from_slice(&(u32::try_from(payload.len()).unwrap()).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn attr_values_payload(fields: &[Option<&[u8]>]) -> Vec<u8> {
    let mut out = vec![0u8; fields.len() * 2];
    for (i, field) in fields.iter().enumerate() {
        if let Some(data) = field {
            let off = u16::try_from(out.len()).unwrap();
            out[i * 2..i * 2 + 2].copy_from_slice(&off.to_le_bytes());
            out.extend_from_slice(data);
        }
    }
    out
}

fn def_body(set_index: u32, tags: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&set_index.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(u32::try_from(tags.len()).unwrap()).to_le_bytes());
    for &tag in tags {
        out.extend_from_slice(&[tag, 0, 0, 0, 0]);
    }
    out
}

fn table_body(entries: &[([u8; 16], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(u16::try_from(entries.len()).unwrap()).to_le_bytes());
    for &(guid, def_id) in entries {
        out.extend_from_slice(&guid);
        out.extend_from_slice(&def_id.to_le_bytes());
    }
    out
}

fn typelib_body(name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&(u32::try_from(units.len()).unwrap()).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn utf16_nul(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for u in s.encode_utf16().chain([0]) {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn ascii_nul(s: &str) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.push(0);
    out
}

fn base_classes() -> &'static [&'static str] {
    &[
        TYPE_LIB_CLASS,
        ATTR_TABLE_CLASS,
        ATTR_DEF_CLASS,
        ATTR_VALUES_CLASS,
        FREEFORM_CLASS,
    ]
}

fn part_phy_payload(vol: f64, density: f64, mass: f64, com: [f64; 3], computed: u32) -> Vec<u8> {
    let f = |vals: &[f64]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let f0 = f(&[vol]);
    let f1 = f(&com);
    let f2 = f(&[1.0]);
    let f3 = f(&[0.0; 9]);
    let f4 = f(&[1.0, 2.0, 3.0]);
    let f5 = f(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let f6 = f(&[0.99]);
    let f7 = f(&[0.1, 0.2, 0.3]);
    let f8 = computed.to_le_bytes().to_vec();
    let f9 = f(&[density]);
    let f10 = f(&[mass]);
    let f11 = f(&com);
    let f12 = f(&[0.99]);
    attr_values_payload(&[
        Some(&f0),
        Some(&f1),
        Some(&f2),
        Some(&f3),
        Some(&f4),
        Some(&f5),
        Some(&f6),
        Some(&f7),
        Some(&f8),
        Some(&f9),
        Some(&f10),
        Some(&f11),
        Some(&f12),
    ])
}

fn asm_phys_payload(mass: f64) -> Vec<u8> {
    let f = |vals: &[f64]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let f0 = f(&[0.0]);
    let f1 = f(&[mass]);
    let f2 = f(&[0.0]);
    let f3 = f(&[0.0; 3]);
    let f4 = f(&[0.0; 3]);
    let f5 = f(&[0.0; 6]);
    let f6 = f(&[1.0, 0.0, 0.0]);
    let f7 = f(&[0.0, 1.0, 0.0]);
    let f8 = f(&[0.0, 0.0, 1.0]);
    let f9 = f(&[0.0; 3]);
    let f10 = f(&[0.0; 3]);
    let f11 = f(&[0.0]);
    let f12 = 0u16.to_le_bytes().to_vec();
    let f13 = vec![0u8; 22];
    attr_values_payload(&[
        Some(&f0),
        Some(&f1),
        Some(&f2),
        Some(&f3),
        Some(&f4),
        Some(&f5),
        Some(&f6),
        Some(&f7),
        Some(&f8),
        Some(&f9),
        Some(&f10),
        Some(&f11),
        Some(&f12),
        Some(&f13),
    ])
}

fn run_project(cfb_bytes: &[u8], design_bodies: &[BodyId], ir: &mut CadIr) -> Option<String> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(cfb_bytes, &arena, &policy).unwrap();
    let snapshot = open_container(&ctx, root).unwrap();
    let member = DocStreams::root(&snapshot);
    let tt_view = member.read(&ctx, "PSMtypetable").unwrap().unwrap();
    let types = TypeTable::parse(tt_view.window()).unwrap();
    project(&ctx, &member, None, design_bodies, ir, &mut Vec::new()).unwrap();
    // Run again with a dummy root cluster so `types` is passed.
    let _ = types;
    member.undecoded_streams_loss().map(|l| l.message)
}

fn run_with_empty_root(
    cfb_bytes: &[u8],
    design_bodies: &[BodyId],
    ir: &mut CadIr,
) -> Option<String> {
    run_with_losses(cfb_bytes, design_bodies, ir, &mut Vec::new())
}

fn run_with_losses(
    cfb_bytes: &[u8],
    design_bodies: &[BodyId],
    ir: &mut CadIr,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<String> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(cfb_bytes, &arena, &policy).unwrap();
    let snapshot = open_container(&ctx, root).unwrap();
    let member = DocStreams::root(&snapshot);
    let tt_view = member.read(&ctx, "PSMtypetable").unwrap().unwrap();
    let types = TypeTable::parse(tt_view.window()).unwrap();
    let _ = member.read(&ctx, "PSMclustertable").unwrap();
    let c0_view = member.read(&ctx, "PSMcluster0").unwrap().unwrap();
    let sm0_view = member
        .read(&ctx, "PSMspacemap/0x00000000")
        .unwrap()
        .unwrap();
    let sm0 = SpaceMap::parse(sm0_view.window()).unwrap();
    let maps = vec![(0, sm0)];
    let c0 = Cluster::parse_many(c0_view.window(), &maps).unwrap();
    project(
        &ctx,
        &member,
        Some((&c0, &types)),
        design_bodies,
        ir,
        losses,
    )
    .unwrap();
    member.undecoded_streams_loss().map(|l| l.message)
}

#[test]
fn decodes_names_freeform_and_mass_props_and_accounts_streams() {
    let tt = build_typetable(base_classes());
    let (c0, sm0) = build_cluster_and_map(0, &[]);
    let (meta, sm1) = build_cluster_and_map(
        1,
        &[
            (0x2000, 0, typelib_body("partattr.tlb")),
            (
                0x2001,
                1,
                table_body(&[
                    (GUID_NAME_ASCII, 0x2002),
                    (GUID_NAME_UTF16, 0x2003),
                    (GUID_PART_PHY_PROPS, 0x2004),
                ]),
            ),
            (
                0x2002,
                2,
                def_body(0, &[TAG_ASCII, TAG_U32, TAG_ASCII, TAG_FLAGS]),
            ),
            (
                0x2003,
                2,
                def_body(1, &[TAG_UTF16, TAG_U32, TAG_UTF16, TAG_FLAGS]),
            ),
            (
                0x2004,
                2,
                def_body(2, &[5, 5, 5, 5, 5, 5, 5, 5, TAG_U32, 5, 5, 5, 5]),
            ),
        ],
    );
    let feat_name = utf16_nul("MainTab");
    let sketch_name = ascii_nul("BaseSketch");
    let flags = 1u32.to_le_bytes();
    let mut ff_payload = Vec::new();
    ff_payload.extend_from_slice(&1u16.to_le_bytes());
    let entry_len = 12u16;
    ff_payload.extend_from_slice(&(4 + entry_len).to_le_bytes());
    ff_payload.extend_from_slice(&3u16.to_le_bytes());
    ff_payload.extend_from_slice(&entry_len.to_le_bytes());
    ff_payload.extend_from_slice(b"id\0\0");
    ff_payload.extend_from_slice(&7u32.to_le_bytes());

    let (uncl, sm2) = build_cluster_and_map(
        2,
        &[
            (
                0x4000,
                3,
                attr_obj_body(
                    10,
                    1,
                    &attr_values_payload(&[Some(&feat_name), None, None, Some(&flags)]),
                ),
            ),
            (
                0x4001,
                3,
                attr_obj_body(
                    11,
                    1,
                    &attr_values_payload(&[Some(&utf16_nul("KeepMe")), None, None, Some(&flags)]),
                ),
            ),
            (
                0x4002,
                3,
                attr_obj_body(
                    20,
                    0,
                    &attr_values_payload(&[Some(&sketch_name), None, None, Some(&flags)]),
                ),
            ),
            (
                0x4003,
                3,
                attr_obj_body(
                    99,
                    2,
                    &part_phy_payload(0.002, 7000.0, 14.0, [0.01, -0.02, 0.03], 1),
                ),
            ),
            (
                0x4004,
                4,
                attr_obj_body(30, FREEFORM_SET_INDEX, &ff_payload),
            ),
        ],
    );
    let ct = build_clustertable(&[
        ("PSMcluster0", &[0]),
        (METADATA_STREAM, &[1]),
        (UNCLUSTERED_STREAM, &[2]),
    ]);
    let bytes = build_cfb(&[
        ("PSMtypetable", tt),
        ("PSMclustertable", ct),
        ("PSMcluster0", c0),
        ("PSMspacemap/0x00000000", sm0),
        (METADATA_STREAM, meta),
        ("PSMspacemap/0x00002000", sm1),
        (UNCLUSTERED_STREAM, uncl),
        ("PSMspacemap/0x00004000", sm2),
    ]);

    let body = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "body"),
        1,
    );
    let mut ir = CadIr::empty();
    ir.design.features.push(Feature::new(
        feature_id(10),
        FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Extrude)),
    ));
    let mut existing = Feature::new(
        feature_id(11),
        FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Extrude)),
    );
    existing.name = Some("ExistingName".to_owned());
    ir.design.features.push(existing);
    ir.design.sketches.push(Sketch::new(
        sketch_id(20),
        feature_id(10),
        SketchPlane::Block,
        SketchSolve::new(EvaluationStatus::Current),
    ));
    ir.model.mass_properties.push(MassProperties {
        id: MassPropertiesId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "mass-properties"),
            0,
        ),
        target: InstanceTarget::new(PhysicsTarget::Body { body: body.clone() }),
        mass: None,
        density: PositiveReal::new(7000.0 * KG_PER_M3_TO_KG_PER_MM3),
        center_of_mass: None,
        inertia: None,
        material: None,
    });

    let remaining = run_with_empty_root(&bytes, &[body], &mut ir);
    assert!(
        remaining.is_none(),
        "expected all streams accounted for, got: {remaining:?}"
    );
    assert_eq!(ir.design.features[0].name.as_deref(), Some("MainTab"));
    assert_eq!(ir.design.features[1].name.as_deref(), Some("ExistingName"));
    assert_eq!(ir.design.sketches[0].name.as_deref(), Some("BaseSketch"));
    assert_eq!(ir.model.mass_properties[0].mass.unwrap().get(), 14.0);
    let com = ir.model.mass_properties[0].center_of_mass.unwrap().get();
    assert!((com.x - 10.0).abs() < 1e-9);
    assert!((com.y + 20.0).abs() < 1e-9);
    assert!((com.z - 30.0).abs() < 1e-9);
}

#[test]
fn decodes_occurrence_names_and_leaves_nonzero_asm_phys_unaccounted() {
    let tt = build_typetable(base_classes());
    let (c0, sm0) = build_cluster_and_map(0, &[]);
    let (meta, sm1) = build_cluster_and_map(
        1,
        &[
            (0x2000, 0, typelib_body("refattr.tlb")),
            (
                0x2001,
                1,
                table_body(&[(GUID_ASM_REF, 0x2002), (GUID_ASM_PHYS, 0x2003)]),
            ),
            (
                0x2002,
                2,
                def_body(
                    0,
                    &[
                        TAG_U32, TAG_U32, TAG_U32, TAG_U32, TAG_UTF16, TAG_UTF16, TAG_UTF16,
                    ],
                ),
            ),
            (0x2003, 2, def_body(1, &[5; 14])),
        ],
    );
    let one = 1u32.to_le_bytes();
    let label = utf16_nul("Plate.psm:1");
    let tag1 = utf16_nul("0001");
    let tag2 = utf16_nul("0002");
    let (refa, sm2) = build_cluster_and_map(
        2,
        &[(
            0x4000,
            3,
            attr_obj_body(
                50,
                0,
                &attr_values_payload(&[
                    Some(&one),
                    Some(&one),
                    Some(&one),
                    Some(&one),
                    Some(&label),
                    Some(&tag1),
                    Some(&tag2),
                ]),
            ),
        )],
    );
    let (phys, sm3) = build_cluster_and_map(
        3,
        &[(0x6000, 3, attr_obj_body(10, 1, &asm_phys_payload(2.5)))],
    );
    let ct = build_clustertable(&[
        ("PSMcluster0", &[0]),
        (METADATA_STREAM, &[1]),
        (REF_ATTR_STREAM, &[2]),
        (PHYS_ATTR_STREAM, &[3]),
    ]);
    let bytes = build_cfb(&[
        ("PSMtypetable", tt),
        ("PSMclustertable", ct),
        ("PSMcluster0", c0),
        ("PSMspacemap/0x00000000", sm0),
        (METADATA_STREAM, meta),
        ("PSMspacemap/0x00002000", sm1),
        (REF_ATTR_STREAM, refa),
        ("PSMspacemap/0x00004000", sm2),
        (PHYS_ATTR_STREAM, phys),
        ("PSMspacemap/0x00006000", sm3),
    ]);

    let mut ir = CadIr::empty();
    let proto = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product"),
        1,
    );
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence_id(50), proto, None));
    let remaining = run_with_empty_root(&bytes, &[], &mut ir).unwrap();
    assert_eq!(ir.model.occurrences[0].name.as_deref(), Some("Plate.psm:1"));
    assert!(remaining.contains(PHYS_ATTR_STREAM));
    assert!(!remaining.contains(REF_ATTR_STREAM));
    assert!(!remaining.contains(METADATA_STREAM));
}

#[test]
fn accounts_unset_asm_phys_and_leaves_malformed_cluster_unaccounted() {
    let tt = build_typetable(base_classes());
    let (c0, sm0) = build_cluster_and_map(0, &[]);
    let (meta, sm1) = build_cluster_and_map(
        1,
        &[
            (0x2000, 0, typelib_body("refattr.tlb")),
            (0x2001, 1, table_body(&[(GUID_ASM_PHYS, 0x2002)])),
            (0x2002, 2, def_body(0, &[5; 14])),
        ],
    );
    let (phys, sm2) = build_cluster_and_map(
        2,
        &[(0x4000, 3, attr_obj_body(10, 0, &asm_phys_payload(0.0)))],
    );
    // Malformed payload: declared length 100 but only 4 bytes.
    let mut bad_body = Vec::new();
    bad_body.extend_from_slice(&10u32.to_le_bytes());
    bad_body.extend_from_slice(&0u16.to_le_bytes());
    bad_body.extend_from_slice(&100u32.to_le_bytes());
    bad_body.extend_from_slice(&[0u8; 4]);
    let (uncl, sm3) = build_cluster_and_map(3, &[(0x6000, 3, bad_body)]);
    let ct = build_clustertable(&[
        ("PSMcluster0", &[0]),
        (METADATA_STREAM, &[1]),
        (PHYS_ATTR_STREAM, &[2]),
        (UNCLUSTERED_STREAM, &[3]),
    ]);
    let bytes = build_cfb(&[
        ("PSMtypetable", tt),
        ("PSMclustertable", ct),
        ("PSMcluster0", c0),
        ("PSMspacemap/0x00000000", sm0),
        (METADATA_STREAM, meta),
        ("PSMspacemap/0x00002000", sm1),
        (PHYS_ATTR_STREAM, phys),
        ("PSMspacemap/0x00004000", sm2),
        (UNCLUSTERED_STREAM, uncl),
        ("PSMspacemap/0x00006000", sm3),
    ]);

    let mut ir = CadIr::empty();
    let remaining = run_with_empty_root(&bytes, &[], &mut ir).unwrap();
    assert!(!remaining.contains(PHYS_ATTR_STREAM));
    assert!(remaining.contains(UNCLUSTERED_STREAM));
}

#[test]
fn places_sketch_feature_name_on_owner_instead_of_sketch() {
    let tt = build_typetable(base_classes());
    let (c0, sm0) = build_cluster_and_map(0, &[]);
    let (meta, sm1) = build_cluster_and_map(
        1,
        &[
            (0x2000, 0, typelib_body("partattr.tlb")),
            (0x2001, 1, table_body(&[(GUID_NAME_UTF16, 0x2002)])),
            (
                0x2002,
                2,
                def_body(0, &[TAG_UTF16, TAG_U32, TAG_UTF16, TAG_FLAGS]),
            ),
        ],
    );
    let flags = 1u32.to_le_bytes();
    let (uncl, sm2) = build_cluster_and_map(
        2,
        &[(
            0x4000,
            3,
            attr_obj_body(
                77,
                0,
                &attr_values_payload(&[Some(&utf16_nul("Profile1")), None, None, Some(&flags)]),
            ),
        )],
    );
    let ct = build_clustertable(&[
        ("PSMcluster0", &[0]),
        (METADATA_STREAM, &[1]),
        (UNCLUSTERED_STREAM, &[2]),
    ]);
    let bytes = build_cfb(&[
        ("PSMtypetable", tt),
        ("PSMclustertable", ct),
        ("PSMcluster0", c0),
        ("PSMspacemap/0x00000000", sm0),
        (METADATA_STREAM, meta),
        ("PSMspacemap/0x00002000", sm1),
        (UNCLUSTERED_STREAM, uncl),
        ("PSMspacemap/0x00004000", sm2),
    ]);

    let mut ir = CadIr::empty();
    let owner = feature_id(88);
    let sk = sketch_id(77);
    ir.design.features.push(Feature::new(
        owner.clone(),
        FeatureDefinition::new(FeatureOperation::Sketch(sk.clone())),
    ));
    ir.design.sketches.push(Sketch::new(
        sk,
        owner,
        SketchPlane::Block,
        SketchSolve::new(EvaluationStatus::Current),
    ));
    let remaining = run_with_empty_root(&bytes, &[], &mut ir);
    assert!(remaining.is_none());
    assert_eq!(ir.design.features[0].name.as_deref(), Some("Profile1"));
    assert!(ir.design.sketches[0].name.is_none());
}

#[test]
fn skips_inconsistent_part_phy_props_and_accounts_without_root() {
    let bad = part_phy_payload(0.002, 7000.0, 99.0, [0.0; 3], 1);
    let tags = [5, 5, 5, 5, 5, 5, 5, 5, TAG_U32, 5, 5, 5, 5];
    let fields = validate_attr_values(&bad, &tags).unwrap();
    assert!(parse_part_phy_props(&fields).is_none());

    let tt = build_typetable(base_classes());
    let bytes = build_cfb(&[("PSMtypetable", tt)]);
    let mut ir = CadIr::empty();
    assert!(run_project(&bytes, &[], &mut ir).is_none());
}

#[test]
fn an_object_that_two_streams_name_differently_stays_unnamed() {
    let tt = build_typetable(base_classes());
    let (c0, sm0) = build_cluster_and_map(0, &[]);
    let (meta, sm1) = build_cluster_and_map(
        1,
        &[
            (0x2000, 0, typelib_body("partattr.tlb")),
            (0x2001, 1, table_body(&[(GUID_NAME_UTF16, 0x2002)])),
            (0x2002, 2, def_body(0, &[TAG_UTF16])),
        ],
    );
    let named = |cid: u32, name: &str| {
        let payload = attr_values_payload(&[Some(&utf16_nul(name))]);
        build_cluster_and_map(cid, &[(cid << 12, 3, attr_obj_body(10, 0, &payload))])
    };
    let (uncl, sm2) = named(2, "First");
    let (refa, sm3) = named(3, "Second");
    let (phys, sm4) = named(4, "First");
    let ct = build_clustertable(&[
        ("PSMcluster0", &[0]),
        (METADATA_STREAM, &[1]),
        (UNCLUSTERED_STREAM, &[2]),
        (REF_ATTR_STREAM, &[3]),
        (PHYS_ATTR_STREAM, &[4]),
    ]);
    let bytes = build_cfb(&[
        ("PSMtypetable", tt),
        ("PSMclustertable", ct),
        ("PSMcluster0", c0),
        ("PSMspacemap/0x00000000", sm0),
        (METADATA_STREAM, meta),
        ("PSMspacemap/0x00002000", sm1),
        (UNCLUSTERED_STREAM, uncl),
        ("PSMspacemap/0x00004000", sm2),
        (REF_ATTR_STREAM, refa),
        ("PSMspacemap/0x00006000", sm3),
        (PHYS_ATTR_STREAM, phys),
        ("PSMspacemap/0x00008000", sm4),
    ]);
    let mut ir = CadIr::empty();
    ir.design.features.push(Feature::new(
        feature_id(10),
        FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Extrude)),
    ));

    let mut losses = Vec::new();
    run_with_losses(&bytes, &[], &mut ir, &mut losses);

    assert_eq!(ir.design.features[0].name, None);
    let codes: Vec<&str> = losses.iter().map(|loss| loss.code.local_code()).collect();
    assert_eq!(codes, ["attributes.name-conflict"]);
    assert!(losses[0].message.starts_with("1 "), "{}", losses[0].message);
}

#[test]
fn rejects_truncated_attr_values_and_bogus_declared_counts() {
    assert!(validate_attr_values(&[], &[TAG_U32]).is_none());
    assert!(validate_attr_values(&[0; 1], &[TAG_U32]).is_none());
    let mut bad_def = def_body(0, &[TAG_U32]);
    // Overwrite field_count (after 4-byte set_index + 2-byte reserved + 4-byte version = offset 10).
    bad_def[10..14].copy_from_slice(&u32::MAX.to_le_bytes());
    let tt = TypeTable::parse(&build_typetable(base_classes())).unwrap();
    let (cluster_bytes, sm_bytes) = build_cluster_and_map(1, &[(0x2002, 2, bad_def)]);
    let sm = SpaceMap::parse(&sm_bytes).unwrap();
    let maps = vec![(1, sm)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    assert!(parse_metadata(&cluster, &tt).is_none());

    let mut bad_table = table_body(&[([1; 16], 0x2002)]);
    bad_table[0..2].copy_from_slice(&u16::MAX.to_le_bytes());
    let (cluster_bytes, sm_bytes) = build_cluster_and_map(1, &[(0x2001, 1, bad_table)]);
    let sm = SpaceMap::parse(&sm_bytes).unwrap();
    let maps = vec![(1, sm)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    assert!(parse_metadata(&cluster, &tt).is_none());
}
