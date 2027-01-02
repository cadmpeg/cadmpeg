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
        let rel = u32::try_from(section.len() - 12).unwrap();
        offsets.push(rel);
        section.extend_from_slice(&[0x01, 0x01]);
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
fn the_neighbours_of_a_trimmed_curve_name_its_source() {
    use crate::om::model_objects::{ChainRow, ChainSource};

    let between = |next: u32, previous: u32| {
        Some(ChainRow {
            curve: None,
            source: ChainSource::Between {
                next: Some(next),
                previous: Some(previous),
            },
        })
    };
    let own = Some(ChainRow {
        curve: None,
        source: ChainSource::Curve(Some(9)),
    });
    let sources = |rows: &[Option<ChainRow>]| {
        let curves = (0..u32::try_from(rows.len()).unwrap()).collect::<Vec<_>>();
        super::loop_sources(&curves, |curve| rows[usize::try_from(curve).unwrap()])
    };
    // The curves of the loop are 1, 2 and 3.
    let rows = [between(2, 3), between(3, 1), between(1, 2)];
    assert_eq!(sources(&rows), [Some(1), Some(2), Some(3)]);
    assert_eq!(sources(&[own, own]), [Some(9), Some(9)]);
    // One neighbour states another curve, one is not known.
    assert_eq!(
        sources(&[between(2, 3), between(3, 1), between(1, 4)]),
        [Some(1), None, Some(3)]
    );
    assert_eq!(
        sources(&[between(2, 3), None, between(1, 2)]),
        [None, None, None]
    );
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

    // The face of each limit is a link: null, one byte, two bytes, and three
    // bytes for an object from the place 4096 on.
    for face in [&[0xff][..], &[0x52], &[0x8a, 0x27], &[0x90, 0x10, 0x00]] {
        let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &exp_sec,
        })
        .unwrap();
        let limited_payload = [
            &thru_payload[..21],
            &[0x00, 0x03, 0x00, 0x01, 0x04, 0x01, 0x01, 0x00, 0x01, 0xff],
            face,
            &[0x05, 0x01, 0x0a, 0x00, 0x00, 0xff],
            face,
            &[0x00, 0x00, 0x02],
        ]
        .concat();
        let limited = parse_extrude_construction(
            &limited_payload,
            &types,
            &ext_links,
            &[],
            &[exp_table],
            &BTreeMap::new(),
        );
        assert_eq!(limited.limits, thru_ext.limits, "{face:02x?}");
    }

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

    // Chamfer: legacy 15-scalar header accepts nonzero 1-, 4-, and 8-byte OM scalars.
    let exp_table = ExpressionObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &exp_sec,
    })
    .unwrap();
    let mut legacy_chamfer = vec![0x13, 0x00, 0x00, 0x01, 0x00];
    legacy_chamfer.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    legacy_chamfer.extend_from_slice(&[0x81, 0x00, 0x00]); // 3x 1-byte scalars
    legacy_chamfer.extend_from_slice(&[0x50, 0x36, 0x00, 0x00]); // 1x 4-byte scalar
    legacy_chamfer.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]); // 1x 8-byte scalar
    legacy_chamfer.extend_from_slice(&[0x00; 10]); // remaining 10x 1-byte scalars (= 15 total)
    legacy_chamfer.extend_from_slice(&[0xf0, 0x02, 0xf0, 0x03, 0xf0, 0x03, 0xff]);
    assert_eq!(
        parse_chamfer_construction(&legacy_chamfer, &ext_links, &[exp_table]),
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
    let mut short_legacy = vec![0x13, 0x00, 0x00, 0x01, 0x00];
    short_legacy.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
    short_legacy.extend_from_slice(&[0x00; 14]);
    short_legacy.extend_from_slice(&[0xf0, 0x02, 0xf0, 0x03, 0xf0, 0x03, 0xff]);
    assert_eq!(
        parse_chamfer_construction(&short_legacy, &ext_links, &[exp_table]),
        None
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
        offs.push(u32::try_from(model_sec.len() - 12).unwrap());
        model_sec.extend_from_slice(o);
    }
    offs.push(u32::try_from(model_sec.len() - 12).unwrap());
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
        25.4,
    );
    assert_eq!(rev.start_angle_expression.as_deref(), Some("p10"));
    assert_eq!(rev.end_angle_expression.as_deref(), Some("p11"));
    assert_eq!(rev.boolean, Some(FeatureBooleanMode::Create));
    assert_eq!(rev.axis.unwrap().origin.get(), Point3::new(25.4, 0.0, 0.0));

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
        25.4,
        &tolerances,
    );
    assert_eq!(draft.angle_expression.as_deref(), Some("p12"));
    assert!((Vector3::from(draft.pull.unwrap()).z - 1.0).abs() < 1e-12);
    assert_eq!(
        draft.neutral.unwrap().origin.get(),
        Point3::new(0.0, 0.0, 50.8)
    );

    // Mirror: plane oid 603.
    let model_table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &model_sec,
    })
    .unwrap();
    let mirror_payload = vec![0x01, 0x00, 0x00, 0x01, 0x00, 0xf0, 0x05];
    let mirror = parse_mirror_construction(
        &mirror_payload,
        &ext_links,
        &[model_table],
        1.0,
        &tolerances,
    )
    .expect("mirror");
    assert_eq!(mirror.plane.origin.get(), Point3::new(0.0, 0.0, 2.0));
}

fn named_expr_with_literal(name: &str, value_text: &str) -> Vec<u8> {
    let mut out = vec![0x04, u8::try_from(name.len() + 2).unwrap()];
    out.extend_from_slice(name.as_bytes());
    out.push(0x00);
    out.push(0x04);
    out.push(u8::try_from(value_text.len() + 2).unwrap());
    out.extend_from_slice(value_text.as_bytes());
    out.push(0x00);
    out.push(0xff);
    out
}

fn encode_om_f64_test(value: f64) -> Vec<u8> {
    if value == 0.0 {
        return vec![0x00];
    }
    let raw = (value * 4.0).to_be_bytes();
    let mut out = vec![raw[0].wrapping_sub(0x10)];
    out.extend_from_slice(&raw[1..8]);
    out
}

fn build_model_section_test(objs: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut sec = Vec::new();
    sec.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0]);
    sec.extend_from_slice(b"OM\x01\x01");
    sec.extend_from_slice(&[0xaa; 16]);
    let mut offs = Vec::new();
    for (_, o) in objs {
        offs.push(u32::try_from(sec.len() - 12).unwrap());
        sec.extend_from_slice(o);
    }
    offs.push(u32::try_from(sec.len() - 12).unwrap());
    sec.extend_from_slice(&0u32.to_le_bytes());
    for off in offs {
        sec.extend_from_slice(&off.to_le_bytes());
    }
    sec.extend_from_slice(&u32::try_from(objs.len()).unwrap().to_le_bytes());
    for (oid, _) in objs {
        sec.extend_from_slice(&oid.to_le_bytes());
    }
    sec.extend_from_slice(&[0x11; 12]);
    sec.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    let plen = u32::try_from(sec.len() - 16).unwrap();
    sec[8..12].copy_from_slice(&plen.to_be_bytes());
    sec
}

#[test]
fn legacy_blend_chamfer_sphere_block_thicken_and_alt_revolve_boolean_decode() {
    let tolerances = Tolerances::default();
    let exp_sec = build_expression_section(&[
        (700, const_scalar_expr_bytes(&[0x00])), // 0.0
        (701, const_scalar_expr_bytes(&[0x01])), // 1.0
        (702, const_scalar_expr_bytes(&[0x02])), // 2.0
        (703, const_scalar_expr_bytes(&encode_om_f64_test(45.0))), // 45.0
        (704, named_expr_bytes("p10")),
        (705, named_expr_bytes("p11")),
        (706, named_expr_bytes("p12")),
    ]);
    let link_sec = build_ext_link_section(&[
        (2, 700), // 0: const 0
        (2, 701), // 1: const 1
        (2, 702), // 2: const 2
        (2, 703), // 3: const 45
        (2, 704), // 4: p10
        (2, 705), // 5: p11
        (2, 706), // 6: p12
        (1, 900), // 7: collector model oid
    ]);
    let ext_links = ExtLinkTable::parse(&link_sec).unwrap();
    let exp_table = || {
        ExpressionObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &exp_sec,
        })
        .unwrap()
    };

    // Boolean component alternate suffix (byte 5 == 0x01).
    let mut bool_alt = vec![0x00];
    bool_alt.extend_from_slice(&BOOLEAN_COMPONENT_MARKER);
    bool_alt.extend_from_slice(&[0x01, 0x01, 0x01, 0x02, 0x50, 0x00, 0x00, 0x00, 0x00, 0x02]);
    bool_alt.extend_from_slice(&BOOLEAN_MODE_SUFFIX_ALT);
    assert_eq!(
        parse_boolean_component_mode(&bool_alt),
        Some(FeatureBooleanMode::Unite)
    );

    // Revolve with negative-flag 0x81 angle prefix.
    let mut rev_neg = vec![
        0x01, 0x00, 0x00, 0x01, 0x00, 0x81, 0x00, 0x00, 0x00, 0xf0, 0x04, 0xf0, 0x05,
    ];
    rev_neg.extend_from_slice(&REVOLVE_AXIS_GAP);
    rev_neg.extend_from_slice(&[0xf0, 0x07]);
    let rev = parse_revolve_construction(
        &rev_neg,
        &ext_links,
        &[],
        &[exp_table()],
        &BTreeMap::new(),
        1.0,
    );
    assert_eq!(rev.start_angle_expression.as_deref(), Some("p10"));
    assert_eq!(rev.end_angle_expression.as_deref(), Some("p11"));

    // Legacy edge-blend constant-radius frame: collector in tok1, radius expression in tok2.
    let mut legacy_blend = vec![
        0x24, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x02, 0xf0, 0x07, 0x01, 0x02, 0xf0, 0x04,
    ];
    legacy_blend.extend_from_slice(&[
        0x00, 0xff, 0xff, 0x00, 0x01, 0x02, 0x2a, 0xff, 0xff, 0x00, 0x01, 0x01, 0x01, 0x00, 0x00,
        0xff, 0x01, 0x03, 0x01, 0x02,
    ]);
    assert_eq!(
        parse_blend_construction(&legacy_blend, &ext_links, &[exp_table()]),
        Some(ResolvedBlend {
            radius_expression: "p10".to_owned(),
        })
    );

    // Legacy chamfer: symmetric (const d2 + 45 deg), asymmetric, offset-and-angle, refusal.
    let make_legacy_chamfer = |t0: u8, t1: u8, t2: u8| {
        let mut p = vec![0x21, 0x00, 0x00, 0x01, 0x00];
        p.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
        p.extend_from_slice(&[0x00; 15]);
        p.extend_from_slice(&[0xf0, t0, 0xf0, t1, 0xf0, t2, 0xff]);
        p
    };
    assert_eq!(
        parse_chamfer_construction(&make_legacy_chamfer(4, 2, 3), &ext_links, &[exp_table()]),
        Some(ResolvedChamfer::Symmetric("p10".to_owned()))
    );
    assert_eq!(
        parse_chamfer_construction(&make_legacy_chamfer(4, 5, 3), &ext_links, &[exp_table()]),
        Some(ResolvedChamfer::Asymmetric {
            first: "p10".to_owned(),
            second: "p11".to_owned(),
        })
    );
    assert_eq!(
        parse_chamfer_construction(&make_legacy_chamfer(4, 2, 6), &ext_links, &[exp_table()]),
        Some(ResolvedChamfer::OffsetAndAngle {
            distance: "p10".to_owned(),
            angle: "p12".to_owned(),
        })
    );
    // Refusal: non-45 constant angle on legacy symmetric chamfer.
    assert_eq!(
        parse_chamfer_construction(&make_legacy_chamfer(4, 2, 1), &ext_links, &[exp_table()]),
        None
    );

    // Sphere primitive with inch scale (25.4).
    let sphere_payload = vec![
        0x15, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0xf0, 0x01, 0xf0,
        0x02, 0xf0, 0x00, 0xf0, 0x04, 0xff,
    ];
    let sp = parse_sphere_construction(&sphere_payload, &ext_links, &[exp_table()], 25.4)
        .expect("sphere");
    assert_eq!(sp.center.get(), Point3::new(25.4, 50.8, 0.0));
    assert_eq!(sp.diameter_expression, "p10");

    // Block 18-expression layout with inch scale.
    let mut block_payload = vec![0x16, 0x00, 0x00, 0x01, 0x00, 0x00];
    // origin (1, 0, 2), sizes (p10, p11, p12), 6 corner scalars, x=(1,0,0), y=(0,1,0)
    for idx in [1u8, 0, 2, 4, 5, 6, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0] {
        block_payload.extend_from_slice(&[0xf0, idx]);
    }
    let blk = parse_block_construction(
        &block_payload,
        &ext_links,
        &[exp_table()],
        25.4,
        &tolerances,
    )
    .expect("block");
    assert_eq!(blk.frame.origin.get(), Point3::new(25.4, 0.0, 50.8));
    assert_eq!(blk.size_expressions, ["p10", "p11", "p12"]);

    // Non-orthogonal block axes must be refused.
    let mut bad_block = vec![0x16, 0x00, 0x00, 0x01, 0x00, 0x00];
    for idx in [0u8, 0, 0, 4, 5, 6, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0] {
        bad_block.extend_from_slice(&[0xf0, idx]);
    }
    assert!(
        parse_block_construction(&bad_block, &ext_links, &[exp_table()], 1.0, &tolerances)
            .is_none()
    );

    // Thicken sheet: first and second offset expressions.
    let thicken_payload = vec![0x33, 0x00, 0x00, 0x01, 0x00, 0x01, 0xf0, 0x04, 0xf0, 0x05];
    assert_eq!(
        parse_thicken_construction(&thicken_payload, &ext_links, &[exp_table()]),
        Some(ResolvedThicken {
            first_offset_expression: "p10".to_owned(),
            second_offset_expression: "p11".to_owned(),
        })
    );
}

#[test]
fn hole_and_pattern_constructions_decode_and_refuse_invalid() {
    let exp_sec = build_expression_section(&[
        (800, const_scalar_expr_bytes(&[0x00])), // 0.0
        (801, const_scalar_expr_bytes(&[0x01])), // 1.0
        (802, const_scalar_expr_bytes(&[0x02])), // 2.0
        (803, const_scalar_expr_bytes(&[0x81])), // -1.0
        (804, named_expr_with_literal("p_dia", "10")),
        (805, named_expr_with_literal("p_dep", "20")),
        (806, named_expr_with_literal("p_tip", "118")),
        (807, named_expr_with_literal("p_hdia", "16")),
        (808, named_expr_with_literal("p_hdep", "5")),
        (809, named_expr_with_literal("p_cnt1", "4")),
        (810, named_expr_with_literal("p_cnt2", "3")),
        (811, named_expr_with_literal("p_cnt_one", "1")),
        (812, named_expr_with_literal("p_pitch1", "25")),
        (813, named_expr_with_literal("p_pitch2", "15")),
        (814, named_expr_with_literal("p_ang", "90")),
    ]);
    // Model section with:
    // idx 0 (oid 900): UGS::POINT (1, 2, 0)
    // idx 1 (oid 901): UGS::DIRR (1, 0, 0)
    // idx 2 (oid 902): UGS::DIRR (0, 1, 0)
    // idx 3 (oid 903): UGS::AXIS origin=(1, 0, 0) dir=(0, 0, 1)
    let pt_obj = vec![
        0x03, 0x01, 0x04, 0x01, 0xc0, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x01, 0x02, 0x00,
    ];
    let dir_x = vec![
        0x00, 0x80, 0xd9, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x03, 0x01,
        0x00, 0x00,
    ];
    let dir_y = vec![
        0x00, 0x80, 0xd9, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x02, 0x01, 0x00, 0x03, 0x00,
        0x01, 0x00,
    ];
    let axis_z = vec![
        0x00, 0x80, 0xf1, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x01,
    ];
    let model_sec =
        build_model_section_test(&[(900, pt_obj), (901, dir_x), (902, dir_y), (903, axis_z)]);

    let link_sec = build_ext_link_section(&[
        (2, 800), // 0: 0.0
        (2, 801), // 1: 1.0
        (2, 802), // 2: 2.0
        (2, 803), // 3: -1.0
        (2, 804), // 4: p_dia
        (2, 805), // 5: p_dep
        (2, 806), // 6: p_tip
        (2, 807), // 7: p_hdia
        (2, 808), // 8: p_hdep
        (2, 809), // 9: p_cnt1=4
        (2, 810), // 10: p_cnt2=3
        (2, 811), // 11: p_cnt_one=1
        (2, 812), // 12: p_pitch1
        (2, 813), // 13: p_pitch2
        (2, 814), // 14: p_ang
        (1, 900), // 15: POINT (1, 2, 0)
        (1, 901), // 16: DIRR +X
        (1, 902), // 17: DIRR +Y
        (1, 903), // 18: AXIS (1,0,0), +Z
    ]);
    let ext_links = ExtLinkTable::parse(&link_sec).unwrap();
    let exp_table = || {
        ExpressionObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &exp_sec,
        })
        .unwrap()
    };
    let model_table = || {
        ModelObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &model_sec,
        })
        .unwrap()
    };

    // 1. Simple blind hole with inline 6-scalar placement (scaled by 25.4).
    let simple_blind = vec![
        0x10, 0x00, 0x00, 0x01, 0x00, 0xff, 0x01, 0x02, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0xf0,
        0x01, 0xf0, 0x02, 0xf0, 0x00, 0xf0, 0x00, 0xf0, 0x00, 0xf0, 0x03, // (1,2,0), (0,0,-1)
        0xf0, 0x04, 0xf0, 0x05, 0xf0, 0x06, 0xff,
    ];
    let h1 = parse_hole_construction(
        &simple_blind,
        "SIMPLE HOLE",
        &ext_links,
        &[model_table()],
        &[exp_table()],
        25.4,
    )
    .expect("simple blind hole");
    assert_eq!(
        h1.shape,
        ResolvedHoleShape::SimpleBlind {
            diameter_expression: "p_dia".to_owned(),
            depth_expression: "p_dep".to_owned(),
            tip_angle_expression: Some("p_tip".to_owned()),
        }
    );
    let (orig, dir) = h1.direct_placement.expect("direct placement");
    assert_eq!(orig.get(), Point3::new(25.4, 50.8, 0.0));
    assert_eq!(*dir.as_raw(), Vector3::new(0.0, 0.0, -1.0));

    // 2. Counterbored blind HOLE PACKAGE referencing UGS::POINT in header.
    let cbore_pkg = vec![
        0x10, 0x00, 0x00, 0x01, 0x00, 0xf0, 0x0f, // header refs POINT oid 900
        0xff, 0x02, 0x02, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, // null inline placement
        0xf0, 0x04, 0xf0, 0x07, 0xf0, 0x05, 0xf0, 0x08, 0xf0, 0x06,
    ];
    let h2 = parse_hole_construction(
        &cbore_pkg,
        "HOLE PACKAGE",
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0,
    )
    .expect("cbore package");
    assert_eq!(
        h2.shape,
        ResolvedHoleShape::HeadedBlind {
            diameter_expression: "p_dia".to_owned(),
            head_diameter_expression: "p_hdia".to_owned(),
            depth_expression: "p_dep".to_owned(),
            head_second_expression: "p_hdep".to_owned(),
            tip_angle_expression: Some("p_tip".to_owned()),
        }
    );
    assert_eq!(h2.package_points.len(), 1);
    assert_eq!(h2.package_points[0].get(), Point3::new(1.0, 2.0, 0.0));

    // 3. Through (ext_code = 3) and until-selected (ext_code = 2) simple holes.
    let simple_thru = vec![
        0x10, 0x00, 0x00, 0x01, 0x00, 0xff, 0x01, 0x02, 0x03, 0x01, 0x00, 0x00, 0x01, 0x00, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xf0, 0x04, 0x00, 0xf0, 0x06, 0xff,
    ];
    let h3 = parse_hole_construction(
        &simple_thru,
        "SIMPLE HOLE",
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0,
    )
    .expect("through hole");
    assert_eq!(
        h3.shape,
        ResolvedHoleShape::SimpleOpen {
            diameter_expression: "p_dia".to_owned(),
            tip_angle_expression: Some("p_tip".to_owned()),
            through: true,
        }
    );
    let mut simple_until = simple_thru;
    simple_until[8] = 0x02;
    let h3b = parse_hole_construction(
        &simple_until,
        "SIMPLE HOLE",
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0,
    )
    .expect("until-selected hole");
    assert_eq!(
        h3b.shape,
        ResolvedHoleShape::SimpleOpen {
            diameter_expression: "p_dia".to_owned(),
            tip_angle_expression: Some("p_tip".to_owned()),
            through: false,
        }
    );

    // 4. Linear 2D pattern (4 along +X, 3 along +Y).
    let mut lin_pat = vec![0x44, 0x00, 0x00, 0x01, 0x00];
    lin_pat.extend_from_slice(&[0x00; 8]);
    // Run 1: cls=0x61, count=4 (f0 09), ff 00 ff 01, pitch1 (f0 0c), span (f0 0c)
    lin_pat.extend_from_slice(&[
        0x61, 0xf0, 0x09, 0xff, 0x00, 0xff, 0x01, 0xf0, 0x0c, 0xf0, 0x0c,
    ]);
    // Run 2: cls=0x61, count=3 (f0 0a), ff 00 ff 01, pitch2 (f0 0d), span (f0 0d)
    lin_pat.extend_from_slice(&[
        0x61, 0xf0, 0x0a, 0xff, 0x00, 0xff, 0x01, 0xf0, 0x0d, 0xf0, 0x0d,
    ]);
    // Tail: ff cls angle ref_dir ff 00 00 01 dir1 dir2
    lin_pat.extend_from_slice(&[
        0xff, 0x62, 0xf0, 0x0e, 0xf0, 0x0e, 0xff, 0x00, 0x00, 0x01, 0xf0, 0x10, 0xf0, 0x11,
    ]);
    let pat_lin =
        parse_pattern_construction(&lin_pat, &ext_links, &[model_table()], &[exp_table()], 1.0)
            .expect("linear 2D pattern");
    match pat_lin {
        ResolvedPattern::Linear { first, second } => {
            assert_eq!(first.count, 4);
            assert_eq!(first.pitch_expression, "p_pitch1");
            assert_eq!(first.direction.unwrap(), UnitVector3::X_AXIS);
            let sec = second.expect("second run");
            assert_eq!(sec.count, 3);
            assert_eq!(sec.pitch_expression, "p_pitch2");
            assert_eq!(sec.direction.unwrap(), UnitVector3::Y_AXIS);
        }
        other @ ResolvedPattern::Circular { .. } => {
            panic!("expected linear pattern, got {other:?}")
        }
    }

    // 5. Circular pattern with radial run (4 around Z axis scaled by 25.4, 3 radial).
    let mut circ_pat = vec![0x44, 0x00, 0x00, 0x01, 0x00];
    circ_pat.extend_from_slice(&[0x00; 8]);
    circ_pat.extend_from_slice(&[
        0x61, 0xf0, 0x09, 0xff, 0x00, 0xff, 0x01, 0xf0, 0x0e, 0xf0, 0x0c, 0xf0, 0x0e, 0x01, 0x61,
        0xf0, 0x0a, 0xff, 0x00, 0xff, 0x01, 0xf0, 0x0d, 0xf0, 0x0d, 0xff, 0x62, 0xf0, 0x0e, 0xf0,
        0x0e, 0xff, 0x00, 0x00, 0xf0, 0x12,
    ]);
    let pat_circ = parse_pattern_construction(
        &circ_pat,
        &ext_links,
        &[model_table()],
        &[exp_table()],
        25.4,
    )
    .expect("circular pattern");
    match pat_circ {
        ResolvedPattern::Circular {
            axis,
            count,
            pitch_angle_expression,
            radial,
        } => {
            assert_eq!(count, 4);
            assert_eq!(pitch_angle_expression, "p_ang");
            assert_eq!(axis.origin.get(), Point3::new(25.4, 0.0, 0.0));
            assert_eq!(axis.direction, UnitVector3::Z_AXIS);
            assert_eq!(radial, Some((3, "p_pitch2".to_owned())));
        }
        other @ ResolvedPattern::Linear { .. } => {
            panic!("expected circular pattern, got {other:?}")
        }
    }

    // 6. Circular pattern without optional ff/00 gap bytes.
    let mut circ_compact = vec![0x44, 0x00, 0x00, 0x01, 0x00];
    circ_compact.extend_from_slice(&[0x00; 8]);
    circ_compact.extend_from_slice(&[
        0x61, 0xf0, 0x09, 0xff, 0x00, 0x01, 0xf0, 0x0e, 0xf0, 0x0c, 0xf0, 0x0e, 0x01, 0x61, 0xf0,
        0x0a, 0xff, 0x00, 0x01, 0xf0, 0x0d, 0xf0, 0x0d, 0xff, 0x62, 0xf0, 0x0e, 0xf0, 0x0e, 0xff,
        0x00, 0xf0, 0x12,
    ]);
    let pat_compact = parse_pattern_construction(
        &circ_compact,
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0,
    )
    .expect("compact circular pattern");
    match pat_compact {
        ResolvedPattern::Circular {
            axis,
            count,
            pitch_angle_expression,
            radial,
        } => {
            assert_eq!(count, 4);
            assert_eq!(pitch_angle_expression, "p_ang");
            assert_eq!(axis.origin.get(), Point3::new(1.0, 0.0, 0.0));
            assert_eq!(axis.direction, UnitVector3::Z_AXIS);
            assert_eq!(radial, Some((3, "p_pitch2".to_owned())));
        }
        other @ ResolvedPattern::Linear { .. } => {
            panic!("expected circular pattern, got {other:?}")
        }
    }

    // 7. Linear pattern with count1 == 1 must be refused.
    let mut bad_lin = lin_pat.clone();
    bad_lin[15] = 0x0b; // p_cnt_one = 1
    assert!(parse_pattern_construction(
        &bad_lin,
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0
    )
    .is_none());

    // 8. Circular pattern missing the ff 00 gap before axis_ref must be refused.
    let mut bad_circ = circ_compact;
    bad_circ[42] = 0x01; // corrupt ff before axis_ref
    assert!(parse_pattern_construction(
        &bad_circ,
        &ext_links,
        &[model_table()],
        &[exp_table()],
        1.0
    )
    .is_none());
}

#[test]
fn extrude_decodes_until_selected_limits_and_refuses_bad_offset_ref() {
    let exp_sec = build_expression_section(&[
        (242, named_expr_bytes("p0")),
        (243, named_expr_bytes("p1")),
        (244, named_expr_bytes("p2")),
    ]);
    let exp_table = || {
        ExpressionObjectTable::parse(OmSectionSpan {
            file_offset: 0,
            bytes: &exp_sec,
        })
        .expect("expression table")
    };
    let link_sec = build_ext_link_section(&[(2, 242), (2, 243), (2, 244)]);
    let ext_links = ExtLinkTable::parse(&link_sec).expect("ext links");
    let types = type_defs(&[
        "UGS::LIMITS_NON_SYMMETRIC",
        "UGS::SNAP_TO_distance",
        "UGS::SNAP_TO_selected",
    ]);

    let make_payload = |limit_body: &[u8]| {
        let mut payload = vec![0x01, 0x00, 0x00, 0x01, 0x00];
        payload.extend_from_slice(&[0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b]);
        payload.extend_from_slice(&[0x2f, 0xa3, 0x74, 0xbc, 0x6a, 0x7e, 0xf9, 0xdb]);
        payload.extend_from_slice(&[0x00, 0x03, 0x00, 0x01]);
        payload.extend_from_slice(limit_body);
        payload
    };

    // Form A on both sides with no offsets (`ff`), followed by `00 00 02`.
    let both_sel = make_payload(&[
        0x03, 0x03, 0x03, 0x00, 0x01, 0x00, 0xff, 0x80, 0x12, 0x03, 0x03, 0x03, 0x00, 0x00, 0x00,
        0xff, 0x80, 0x13, 0x00, 0x00, 0x02,
    ]);
    assert_eq!(
        parse_extrude_construction(
            &both_sel,
            &types,
            &ext_links,
            &[],
            &[exp_table()],
            &BTreeMap::new(),
        )
        .limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::Selected,
            end: ResolvedExtrudeLimit::Selected,
        })
    );

    // Form A with named offset expressions on both sides.
    let both_sel_off = make_payload(&[
        0x03, 0x03, 0x03, 0x00, 0x01, 0x00, 0xf0, 0x01, 0x80, 0x2a, 0x03, 0x03, 0x03, 0x00, 0x00,
        0x00, 0xf0, 0x02, 0x80, 0x29, 0x00, 0x00, 0x02,
    ]);
    assert_eq!(
        parse_extrude_construction(
            &both_sel_off,
            &types,
            &ext_links,
            &[],
            &[exp_table()],
            &BTreeMap::new(),
        )
        .limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::Selected,
            end: ResolvedExtrudeLimit::Selected,
        })
    );

    // Form A with an unresolved offset expression reference must be refused.
    let bad_off = make_payload(&[
        0x03, 0x03, 0x03, 0x00, 0x01, 0x00, 0xf0, 0x7f, 0x80, 0x2a, 0x03, 0x03, 0x03, 0x00, 0x00,
        0x00, 0xff, 0x80, 0x29, 0x00, 0x00, 0x02,
    ]);
    assert_eq!(
        parse_extrude_construction(
            &bad_off,
            &types,
            &ext_links,
            &[],
            &[exp_table()],
            &BTreeMap::new(),
        )
        .limits,
        None
    );

    // Form B end side paired with start distance (`01 06 01 00 00 ff <u15>`).
    let dist_then_sel_b = make_payload(&[
        0x02, 0x01, 0x01, 0x00, 0x01, 0xf0, 0x00, 0x01, 0x03, 0x01, 0x06, 0x01, 0x00, 0x00, 0xff,
        0x80, 0x50, 0x00, 0x00, 0x02,
    ]);
    assert_eq!(
        parse_extrude_construction(
            &dist_then_sel_b,
            &types,
            &ext_links,
            &[],
            &[exp_table()],
            &BTreeMap::new(),
        )
        .limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::Distance("p0".to_owned()),
            end: ResolvedExtrudeLimit::Selected,
        })
    );

    // Form B with flag byte 0x00 followed by a repeated limits block.
    let dist_then_sel_b0 = make_payload(&[
        0x02, 0x01, 0x01, 0x00, 0x01, 0xf0, 0x00, 0x01, 0x03, 0x01, 0x06, 0x00, 0x00, 0x00, 0xff,
        0x80, 0x66, 0x01, 0x02, 0x01, 0x01, 0x00, 0x01, 0xf0, 0x01, 0x01,
    ]);
    assert_eq!(
        parse_extrude_construction(
            &dist_then_sel_b0,
            &types,
            &ext_links,
            &[],
            &[exp_table()],
            &BTreeMap::new(),
        )
        .limits,
        Some(ResolvedExtrudeLimits::Between {
            start: ResolvedExtrudeLimit::Distance("p0".to_owned()),
            end: ResolvedExtrudeLimit::Selected,
        })
    );
}

#[test]
fn mirror_decodes_inline_householder_matrix_and_rejects_invalid_frames() {
    let link_sec = build_ext_link_section(&[]);
    let ext_links = ExtLinkTable::parse(&link_sec).unwrap_or_else(|| {
        let sec = build_ext_link_section(&[(1, 1), (1, 2)]);
        ExtLinkTable::parse(&sec).expect("ext links")
    });
    let tolerances = Tolerances::default();

    let build_mirror_payload = |entries: [f64; 12], suffix: &[u8]| {
        let mut out = vec![0x33, 0x00, 0x00, 0x01, 0x00, 0x00];
        out.extend_from_slice(&[
            0xff, 0x06, 0xff, 0xff, 0xff, 0xff, 0x01, 0xff, 0x00, 0x00, 0x01, 0x02, 0x42,
        ]);
        for v in entries {
            out.extend_from_slice(&encode_om_f64_test(v));
        }
        out.extend_from_slice(suffix);
        out
    };
    let good_suffix = [
        0x00, 0x00, 0x00, 0x01, 0x01, 0x03, 0x02, 0x01, 0x01, 0x00, 0x00, 0xff,
    ];

    // Axis-aligned reflection across x = 5.0 (t_x = 10.0), scaled from inches.
    let axis_payload = build_mirror_payload(
        [-1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        &good_suffix,
    );
    let mirror = parse_mirror_construction(&axis_payload, &ext_links, &[], 25.4, &tolerances)
        .expect("axis-aligned mirror");
    assert!((mirror.plane.origin.get().x - 127.0).abs() < 1e-9);
    assert!(mirror.plane.origin.get().y.abs() < 1e-9);
    assert!(mirror.plane.origin.get().z.abs() < 1e-9);
    assert!((Vector3::from(mirror.plane.normal).x.abs() - 1.0).abs() < 1e-9);
    assert!(mirror.plane.is_orthonormal(&tolerances));

    // Oblique reflection across plane with normal n = (0.6, 0.0, -0.8) through
    // point p0 = 4.0 * n -> t = 2 * (n . p0) * n = 8.0 * n.
    let (nx, ny, nz) = (0.6, 0.0, -0.8);
    let (tx, ty, tz) = (8.0 * nx, 8.0 * ny, 8.0 * nz);
    let oblique_payload = build_mirror_payload(
        [
            1.0 - 2.0 * nx * nx,
            -2.0 * nx * ny,
            -2.0 * nx * nz,
            tx,
            -2.0 * ny * nx,
            1.0 - 2.0 * ny * ny,
            -2.0 * ny * nz,
            ty,
            -2.0 * nz * nx,
            -2.0 * nz * ny,
            1.0 - 2.0 * nz * nz,
            tz,
        ],
        &good_suffix,
    );
    let oblique = parse_mirror_construction(&oblique_payload, &ext_links, &[], 1.0, &tolerances)
        .expect("oblique mirror");
    let got_n = Vector3::from(oblique.plane.normal);
    assert!((got_n.dot(Vector3::new(nx, ny, nz)).abs() - 1.0).abs() < 1e-9);
    assert!((oblique.plane.origin.get().x - 4.0 * nx).abs() < 1e-9);
    assert!((oblique.plane.origin.get().z - 4.0 * nz).abs() < 1e-9);
    assert!(oblique.plane.is_orthonormal(&tolerances));

    // Reject identity matrix (det == +1, not a reflection).
    let identity = build_mirror_payload(
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        &good_suffix,
    );
    assert!(parse_mirror_construction(&identity, &ext_links, &[], 1.0, &tolerances).is_none());

    // Reject translation not parallel to the reflection normal.
    let bad_trans = build_mirror_payload(
        [-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 0.0, 0.0, 1.0, 0.0],
        &good_suffix,
    );
    assert!(parse_mirror_construction(&bad_trans, &ext_links, &[], 1.0, &tolerances).is_none());

    // Reject wrong trailing suffix.
    let mut bad_suffix = good_suffix;
    bad_suffix[11] = 0x00;
    let wrong_tail = build_mirror_payload(
        [-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        &bad_suffix,
    );
    assert!(parse_mirror_construction(&wrong_tail, &ext_links, &[], 1.0, &tolerances).is_none());
}
