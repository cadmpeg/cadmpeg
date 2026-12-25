// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::Vector3;

use super::*;
use crate::om::model_objects::OmSectionSpan;

fn build_ext_link_section(rows: &[(u8, u32)]) -> Vec<u8> {
    let mut bytes = vec![0u8; 24];
    for &(section_kind, oid) in rows {
        bytes.push(0x05);
        bytes.push(section_kind);
        if oid < 0x80 {
            bytes.push(u8::try_from(oid).unwrap());
        } else if oid < 0x2000 {
            bytes.push(0x80 | u8::try_from(oid >> 8).unwrap());
            bytes.push(u8::try_from(oid & 0xff).unwrap());
        } else {
            bytes.push(0xa0 | u8::try_from((oid >> 16) & 0x1f).unwrap());
            bytes.push(u8::try_from((oid >> 8) & 0xff).unwrap());
            bytes.push(u8::try_from(oid & 0xff).unwrap());
        }
        bytes.push(0x01);
        bytes.push(0x01);
        bytes.push(0x4e);
    }
    bytes
}

fn build_expression_section(objects: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut section = Vec::new();
    section.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
    section.extend_from_slice(&[0, 0, 0, 0]);
    section.extend_from_slice(b"OM\x01\x01");
    section.extend_from_slice(b"UGS::EXP_expression\x00");

    let mut offsets = Vec::new();
    for (_, obj) in objects {
        // Object bytes start at `14 + offset`, so `offset = len - 14`.
        let rel = u32::try_from(section.len() - 14).unwrap();
        offsets.push(rel);
        section.extend_from_slice(obj);
    }
    // Index table with exact `run == count` offsets (no trailing sentinel).
    section.extend_from_slice(&0u32.to_le_bytes());
    for off in offsets {
        section.extend_from_slice(&off.to_le_bytes());
    }
    section.extend_from_slice(&u32::try_from(objects.len()).unwrap().to_le_bytes());
    for (oid, _) in objects {
        section.extend_from_slice(&oid.to_le_bytes());
    }
    let payload_len = u32::try_from(section.len() - 16).unwrap();
    section[8..12].copy_from_slice(&payload_len.to_be_bytes());
    section
}

fn named_expr_bytes(name: &str) -> Vec<u8> {
    let mut out = vec![0x04, u8::try_from(name.len() + 2).unwrap()];
    out.extend_from_slice(name.as_bytes());
    out.push(0x00);
    out.extend_from_slice(&[0x06, 0x01, 0xff]);
    out
}

fn const_scalar_expr_bytes(encoded_scalar: &[u8]) -> Vec<u8> {
    let mut out = vec![
        0x00, 0x00, 0xff, 0x00, 0x00, 0x21, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00,
    ];
    out.extend_from_slice(encoded_scalar);
    out.push(0xff);
    out
}

fn type_defs<'a>(names: &[&'a str]) -> Vec<TypeDefinition<'a>> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| TypeDefinition {
            offset: i * 16,
            name,
            registry_tail: &[],
        })
        .collect()
}

#[test]
fn boolean_component_decodes_create_unite_subtract_intersect_and_refuses_mismatch() {
    let build = |has_target: bool, mode: u8| {
        let mut p = vec![0x00, 0x00];
        p.extend_from_slice(&BOOLEAN_COMPONENT_MARKER);
        p.push(0x01);
        if has_target {
            p.extend_from_slice(&[0x01, 0x01, 0x02, 0x50, 0x00, 0x00]);
        } else {
            p.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0xff]);
        }
        p.extend_from_slice(&[0x00, 0x00, mode]);
        p.extend_from_slice(&BOOLEAN_MODE_SUFFIX);
        p
    };
    assert_eq!(
        parse_boolean_component_mode(&build(false, 1)),
        Some(FeatureBooleanMode::Create)
    );
    assert_eq!(
        parse_boolean_component_mode(&build(true, 2)),
        Some(FeatureBooleanMode::Unite)
    );
    assert_eq!(
        parse_boolean_component_mode(&build(true, 3)),
        Some(FeatureBooleanMode::Subtract)
    );
    assert_eq!(
        parse_boolean_component_mode(&build(true, 4)),
        Some(FeatureBooleanMode::Intersect)
    );
    // Refusals: Create with target, Unite without target, unknown mode.
    assert_eq!(parse_boolean_component_mode(&build(true, 1)), None);
    assert_eq!(parse_boolean_component_mode(&build(false, 2)), None);
    assert_eq!(parse_boolean_component_mode(&build(true, 5)), None);
}

#[test]
fn extrude_decodes_non_symmetric_and_symmetric_limits_and_chamfer_and_blend() {
    let exp_sec = build_expression_section(&[
        (242, named_expr_bytes("p0")),
        (243, named_expr_bytes("p1")),
        (283, named_expr_bytes("p8")),
        (284, named_expr_bytes("p9")),
        (301, named_expr_bytes("p13")),
    ]);
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .expect("expression table");
    let link_sec = build_ext_link_section(&[(2, 242), (2, 243), (2, 283), (2, 284), (2, 301)]);
    let ext_links = ExtLinkTable::parse(&link_sec).expect("ext links");
    let types = type_defs(&[
        "UGS::LIMITS_NON_SYMMETRIC",
        "UGS::LIMITS_SYMMETRIC",
        "UGS::SNAP_TO_distance",
        "UGS::SNAP_TO_thru_all",
        "UGS::SNAP_TO_thru_next",
    ]);

    // Non-symmetric extrude: p0..p1
    let mut ns_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00];
    ns_payload.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    ns_payload.extend_from_slice(&[0x2f, 0xa3, 0x74, 0xbc, 0x6a, 0x7e, 0xf9, 0xdb]);
    ns_payload.extend_from_slice(&[
        0x00, 0x03, 0x00, 0x01, 0x03, 0x01, 0x01, 0x00, 0x01, 0xf0, 0x00, 0x01, 0x03, 0x01, 0x01,
        0x00, 0x00, 0xf0, 0x01, 0x01, 0x00, 0x00, 0x02,
    ]);
    let ext = parse_extrude_construction(
        &ns_payload,
        &types,
        &ext_links,
        &[],
        &[exp_table],
        &BTreeMap::new(),
    );
    assert_eq!(
        ext.limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::Distance("p0".to_owned()),
            end: ResolvedExtrudeLimit::Distance("p1".to_owned()),
        })
    );

    // Non-symmetric extrude with ThroughAll start and Next end.
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let mut thru_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00];
    thru_payload.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    thru_payload.extend_from_slice(&[0x2f, 0xa3, 0x74, 0xbc, 0x6a, 0x7e, 0xf9, 0xdb]);
    thru_payload.extend_from_slice(&[
        0x00, 0x03, 0x00, 0x01, 0x04, 0x01, 0x01, 0x00, 0x01, 0xff, 0x8a, 0x27, 0x05, 0x01, 0x0a,
        0x00, 0x00, 0xff, 0x52, 0x00, 0x00, 0x02,
    ]);
    let thru_ext = parse_extrude_construction(
        &thru_payload,
        &types,
        &ext_links,
        &[],
        &[exp_table],
        &BTreeMap::new(),
    );
    assert_eq!(
        thru_ext.limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::ThroughAll,
            end: ResolvedExtrudeLimit::Next,
        })
    );

    // Symmetric extrude: p1
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let mut sym_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00];
    sym_payload.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    sym_payload.extend_from_slice(&[0x2f, 0xa3, 0x74, 0xbc, 0x6a, 0x7e, 0xf9, 0xdb]);
    sym_payload.extend_from_slice(&[
        0x00, 0x03, 0x00, 0x02, 0x03, 0x01, 0x01, 0x00, 0x01, 0xf0, 0x01, 0x01, 0x00, 0x00, 0x02,
    ]);
    let sym = parse_extrude_construction(
        &sym_payload,
        &types,
        &ext_links,
        &[],
        &[exp_table],
        &BTreeMap::new(),
    );
    assert_eq!(
        sym.limits,
        Some(ResolvedExtrudeLimits::SymmetricTotal("p1".to_owned()))
    );

    // Chamfer: symmetric, asymmetric, offset-and-angle
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let make_chamfer = |slots: &[u8]| {
        let mut p = vec![0x2d, 0x00, 0x00, 0x01, 0x00];
        p.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
        p.extend_from_slice(&[0x01, 0x02, 0xf0, 0x00, 0x01, 0x02, 0x30]);
        p.extend_from_slice(slots);
        p
    };
    assert_eq!(
        parse_chamfer_construction(
            &make_chamfer(&[0xf0, 0x02, 0xff, 0xff]),
            &ext_links,
            &[exp_table]
        ),
        Some(ResolvedChamfer::Symmetric("p8".to_owned()))
    );
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    assert_eq!(
        parse_chamfer_construction(
            &make_chamfer(&[0xf0, 0x02, 0xf0, 0x03, 0xff]),
            &ext_links,
            &[exp_table]
        ),
        Some(ResolvedChamfer::Asymmetric {
            first: "p8".to_owned(),
            second: "p9".to_owned(),
        })
    );
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    assert_eq!(
        parse_chamfer_construction(
            &make_chamfer(&[0xf0, 0x02, 0xff, 0xf0, 0x03]),
            &ext_links,
            &[exp_table]
        ),
        Some(ResolvedChamfer::OffsetAndAngle {
            distance: "p8".to_owned(),
            angle: "p9".to_owned(),
        })
    );

    // Blend constant radius
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let mut blend_payload = vec![0x24, 0x00, 0xf0, 0x04];
    blend_payload.extend_from_slice(&BLEND_RADIUS_SUFFIX);
    blend_payload.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    assert_eq!(
        parse_blend_construction(&blend_payload, &ext_links, &[exp_table]),
        Some(ResolvedBlend {
            radius_expression: "p13".to_owned(),
        })
    );
}

#[test]
fn shell_and_cylinder_decode_exact_om_expressions() {
    let exp_sec = build_expression_section(&[
        (400, const_scalar_expr_bytes(&[0x00])),
        (401, const_scalar_expr_bytes(&[0x00])),
        (402, const_scalar_expr_bytes(&[0x02])),
        (403, const_scalar_expr_bytes(&[0x00])),
        (404, const_scalar_expr_bytes(&[0x00])),
        (405, const_scalar_expr_bytes(&[0x81])),
        (406, named_expr_bytes("p73")),
        (407, named_expr_bytes("p74")),
    ]);
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let link_sec = build_ext_link_section(&[
        (2, 400),
        (2, 401),
        (2, 402),
        (2, 403),
        (2, 404),
        (2, 405),
        (2, 406),
        (2, 407),
    ]);
    let ext_links = ExtLinkTable::parse(&link_sec).unwrap();

    // Shell: tol + 6 scalars + thick_ref ff ff
    let mut shell_payload = vec![0x13, 0x00, 0x00, 0x01, 0x00];
    shell_payload.extend_from_slice(&[0x2f, 0x04, 0xf8, 0xb5, 0x88, 0xe3, 0x68, 0xf1]);
    shell_payload.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x00]);
    shell_payload.extend_from_slice(&[0xf0, 0x06, 0xff, 0xff]);
    assert_eq!(
        parse_shell_construction(&shell_payload, &ext_links, &[exp_table]),
        Some(ResolvedShell {
            thickness_expression: "p73".to_owned(),
        })
    );

    // Cylinder: 6 const scalars + diameter + height
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let mut cyl_payload = vec![
        0x23, 0x00, 0x00, 0x01, 0x00, 0x01, 0x01, 0x00, 0x00, 0x80, 0x80, 0x81,
    ];
    for idx in 0u8..8 {
        cyl_payload.extend_from_slice(&[0xf0, idx]);
    }
    let cyl =
        parse_cylinder_construction(&cyl_payload, &ext_links, &[exp_table]).expect("cylinder");
    assert_eq!(cyl.origin.get(), Point3::new(0.0, 0.0, 2.0));
    assert_eq!(*cyl.axis.as_raw(), Vector3::new(0.0, 0.0, -1.0));
    assert_eq!(cyl.diameter_expression, "p73");
    assert_eq!(cyl.height_expression, "p74");
}

#[test]
fn revolve_tube_draft_and_mirror_decode_cross_section_operands() {
    let tolerances = Tolerances::default();
    let exp_sec = build_expression_section(&[
        (500, named_expr_bytes("p10")),
        (501, named_expr_bytes("p11")),
        (502, named_expr_bytes("p12")),
    ]);
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();

    // Minimal model section with:
    // idx 0 (oid 600): UGS::MATRIX (XY plane)
    // idx 1 (oid 601): UGS::DIRR (0, 0, 1)
    // idx 2 (oid 602): UGS::AXIS origin=(1,0,0) dir=(0,1,0)
    // idx 3 (oid 603): DatumPlane origin=(0,0,2) normal=(0,0,1) mat=idx0 (0x3d)
    let mut mat = vec![0x00, 0x38, 0x01, 0x03, 0x02];
    mat.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0x01, 0x00]);
    let dir = vec![
        0x00, 0x80, 0xd9, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x03, 0x00,
        0x00, 0x01,
    ];
    let axis = vec![
        0x00, 0x80, 0xf1, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x01,
        0x00, 0x00, 0x00, 0x01, 0x00,
    ];
    let plane = vec![
        0x06, 0x00, 0xe0, 0x40, 0x01, 0x00, 0x61, 0x3d, 0xcc, 0x04, 0x00, 0x20, 0x01, 0x13, 0x00,
        0x00, 0x02, 0x00, 0x00, 0x01,
    ];
    let mut model_sec = Vec::new();
    model_sec.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0]);
    model_sec.extend_from_slice(b"OM\x01\x01");
    model_sec.extend_from_slice(&[0xaa; 16]);
    let objs = [(600u32, mat), (601, dir), (602, axis), (603, plane)];
    let mut offs = Vec::new();
    for (_, o) in &objs {
        offs.push(u32::try_from(model_sec.len() - 15).unwrap());
        model_sec.extend_from_slice(o);
    }
    offs.push(u32::try_from(model_sec.len() - 15).unwrap());
    model_sec.extend_from_slice(&0u32.to_le_bytes());
    for off in offs {
        model_sec.extend_from_slice(&off.to_le_bytes());
    }
    model_sec.extend_from_slice(&u32::try_from(objs.len()).unwrap().to_le_bytes());
    for (oid, _) in &objs {
        model_sec.extend_from_slice(&oid.to_le_bytes());
    }
    model_sec.extend_from_slice(&[0x11; 12]);
    model_sec.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    let plen = u32::try_from(model_sec.len() - 16).unwrap();
    model_sec[8..12].copy_from_slice(&plen.to_be_bytes());
    let model_table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &model_sec,
    })
    .unwrap();

    let link_sec =
        build_ext_link_section(&[(2, 500), (2, 501), (2, 502), (1, 601), (1, 602), (1, 603)]);
    let ext_links = ExtLinkTable::parse(&link_sec).unwrap();

    // Revolve: angles p10..p11, axis oid 602, Create boolean.
    let mut rev_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00];
    rev_payload.extend_from_slice(&REVOLVE_ANGLES_PREFIX);
    rev_payload.extend_from_slice(&[0xf0, 0x00, 0xf0, 0x01]);
    rev_payload.extend_from_slice(&REVOLVE_AXIS_GAP);
    rev_payload.extend_from_slice(&[0xf0, 0x04]);
    rev_payload.extend_from_slice(&BOOLEAN_COMPONENT_MARKER);
    rev_payload.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0x00, 0x01]);
    rev_payload.extend_from_slice(&BOOLEAN_MODE_SUFFIX);
    let rev = parse_revolve_construction(
        &rev_payload,
        &ext_links,
        &[model_table],
        &[exp_table],
        &BTreeMap::new(),
    );
    assert_eq!(rev.start_angle_expression.as_deref(), Some("p10"));
    assert_eq!(rev.end_angle_expression.as_deref(), Some("p11"));
    assert_eq!(rev.boolean, Some(FeatureBooleanMode::Create));
    assert_eq!(rev.axis.unwrap().origin.get(), Point3::new(1.0, 0.0, 0.0));

    // Tube: UGS::SWEEP_cable_parms with outer p10, inner p11.
    let types = type_defs(&["UGS::SWEEP_cable_parms"]);
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let tube_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00, 0xf0, 0x00, 0xf0, 0x01];
    let tube =
        parse_tube_construction(&tube_payload, &types, &ext_links, &[exp_table]).expect("tube");
    assert_eq!(tube.outer_diameter_expression, "p10");
    assert_eq!(tube.inner_diameter_expression.as_deref(), Some("p11"));

    // Draft: angle p12, pull oid 601, neutral oid 603.
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let model_table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &model_sec,
    })
    .unwrap();
    let draft_payload = vec![
        0x01, 0x00, 0x00, 0x01, 0x00, 0xf0, 0x02, 0xf0, 0x03, 0xf0, 0x05,
    ];
    let draft = parse_draft_construction(
        &draft_payload,
        &ext_links,
        &[model_table],
        &[exp_table],
        &tolerances,
    );
    assert_eq!(draft.angle_expression.as_deref(), Some("p12"));
    assert!((Vector3::from(draft.pull.unwrap()).z - 1.0).abs() < 1e-12);
    assert_eq!(
        draft.neutral.unwrap().origin.get(),
        Point3::new(0.0, 0.0, 2.0)
    );

    // Mirror: plane oid 603.
    let model_table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &model_sec,
    })
    .unwrap();
    let mirror_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00, 0xf0, 0x05];
    let mirror =
        parse_mirror_construction(&mirror_payload, &ext_links, &[model_table], &tolerances)
            .expect("mirror");
    assert_eq!(mirror.plane.origin.get(), Point3::new(0.0, 0.0, 2.0));
}
