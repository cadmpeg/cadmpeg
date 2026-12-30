// SPDX-License-Identifier: Apache-2.0
//! Unit tests for carrier-owned attribute chains, `bdycol-kcp` body-collection
//! records, and ACIS binary header decoding in `brep`.

use super::{
    emit_attributes, id, AsmBrep, DecodePurpose, FastSet, Record, Token, FORMAT, R_CURVE,
    R_EMITTED_BODY, R_EMITTED_ENTITY, R_POINT, R_SURFACE,
};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::ids::{CurveId, PointId, SurfaceId};

fn record(index: usize, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

#[test]
fn carrier_attribute_chains_and_nested_owners_attach_to_emitted_carriers() {
    let records = [
        record(0, "plane-surface", vec![Token::Ref(3)]),
        record(1, "straight-curve", vec![Token::Ref(4)]),
        record(2, "point", vec![Token::Ref(5)]),
        record(
            3,
            "surf-twe-attrib",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(6),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Long(4),
            ],
        ),
        record(
            4,
            "cur-twe-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Long(12),
            ],
        ),
        record(
            5,
            "custom-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Long(7),
            ],
        ),
        record(
            6,
            "surf-twe-attrib",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(3),
                Token::Ref(3),
                Token::Long(9),
            ],
        ),
        // Unemitted surface must not emit its attribute chain.
        record(7, "plane-surface", vec![Token::Ref(8)]),
        record(
            8,
            "surf-twe-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Long(1),
            ],
        ),
    ];
    let mut brep = AsmBrep::default();
    let emitted = emit_attributes(
        &mut brep,
        &records,
        &[
            (0, R_SURFACE | R_EMITTED_ENTITY),
            (1, R_CURVE | R_EMITTED_ENTITY),
            (2, R_POINT | R_EMITTED_ENTITY),
            (7, R_SURFACE),
        ],
    );
    assert_eq!(emitted, FastSet::from_iter([3, 4, 5, 6]));
    let expected_surf = AttributeTarget::Surface(SurfaceId::from(id(FORMAT, 0)));
    let expected_curve = AttributeTarget::Curve(CurveId::from(id(FORMAT, 1)));
    let expected_point = AttributeTarget::Point(PointId::from(id(FORMAT, 2)));
    assert_eq!(
        brep.attributes
            .iter()
            .map(|attr| (attr.id.as_str(), &attr.target.entity))
            .collect::<Vec<_>>(),
        [
            ("f3d:brep:attribute#3", &expected_surf),
            ("f3d:brep:attribute#6", &expected_surf),
            ("f3d:brep:attribute#4", &expected_curve),
            ("f3d:brep:attribute#5", &expected_point),
        ]
    );
}

#[test]
fn body_collection_records_project_only_when_header_and_body_refs_validate() {
    let records = [
        record(0, "body", vec![Token::Ref(-1)]),
        record(1, "body", vec![Token::Ref(-1)]),
        record(2, "body", vec![Token::Ref(-1)]),
        // Legacy 3-token prefix: [attr, flag, count, body_refs...]
        record(
            3,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(1),
                Token::Long(2),
                Token::Ref(0),
                Token::Ref(1),
            ],
        ),
        // Save-format-700+ 4-token prefix: [attr, entity_id, flag, count, body_refs...]
        record(
            4,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Long(1),
                Token::Long(1),
                Token::Ref(1),
            ],
        ),
        // Rejected: references an unemitted body (#2).
        record(
            5,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(1),
                Token::Long(1),
                Token::Ref(2),
            ],
        ),
        // Rejected: count does not match trailing reference count.
        record(
            6,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(1),
                Token::Long(2),
                Token::Ref(0),
            ],
        ),
        // Rejected: non-null attribute head.
        record(
            7,
            "bdycol-kcp",
            vec![Token::Ref(9), Token::Long(1), Token::Long(1), Token::Ref(0)],
        ),
        // Empty save-format-700+ collection: [attr, entity_id, flag, 0].
        record(
            8,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Long(1),
                Token::Long(0),
            ],
        ),
        // Rejected: non-ref tail token after a 4-token header with count = 1.
        record(
            9,
            "bdycol-kcp",
            vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Long(1),
                Token::Long(1),
                Token::Long(99),
            ],
        ),
    ];
    let mut brep = AsmBrep::default();
    let emitted = emit_attributes(
        &mut brep,
        &records,
        &[(0, R_EMITTED_BODY), (1, R_EMITTED_BODY)],
    );
    assert_eq!(emitted, FastSet::from_iter([3, 4, 8]));
    assert_eq!(brep.attributes.len(), 3);
    assert_eq!(brep.attributes[0].id.as_str(), "f3d:brep:attribute#3");
    assert_eq!(brep.attributes[0].name, "bdycol-kcp");
    assert_eq!(brep.attributes[0].target.entity, AttributeTarget::Document);
    assert_eq!(
        brep.attributes[0].values,
        vec![
            Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
            Some(AttributeValue::Integer(1)),
            Some(AttributeValue::Integer(2)),
            Some(AttributeValue::Reference("f3d:brep:entity#0".into())),
            Some(AttributeValue::Reference("f3d:brep:entity#1".into())),
        ]
    );
    assert_eq!(brep.attributes[1].id.as_str(), "f3d:brep:attribute#4");
    assert_eq!(brep.attributes[1].target.entity, AttributeTarget::Document);
    assert_eq!(brep.attributes[2].id.as_str(), "f3d:brep:attribute#8");
    assert_eq!(brep.attributes[2].target.entity, AttributeTarget::Document);
}

#[test]
fn decode_with_purpose_workers_reads_acis_binary_header_version() {
    let mut bytes = b"ACIS BinaryFile".to_vec();
    bytes.resize(crate::layout::acisheader_binaryfile4::LEN, 0);
    bytes[crate::layout::acisheader_binaryfile4::SAVE_FORMAT_VERSION
        ..crate::layout::acisheader_binaryfile4::SAVE_FORMAT_VERSION + 4]
        .copy_from_slice(&700_u32.to_le_bytes());
    bytes.extend_from_slice(&[7, 0, 7, 0, 7, 0]);
    for _ in 0..3 {
        bytes.push(6);
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    let brep = crate::test_support::with_service_context(&bytes, |ctx| {
        super::super::decode_with_purpose_workers(
            ctx,
            &[],
            &bytes,
            "stream",
            FORMAT,
            DecodePurpose::Model,
            1,
        )
        .expect("ACIS binary header decodes cleanly")
    })
    .expect("service context");
    assert!(brep.bodies.is_empty());
}

#[test]
fn eye_refinement_records_emit_only_when_referenced_and_valid() {
    let records = [
        record(0, "body", vec![Token::Ref(1)]),
        record(
            1,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(2),
                Token::Ref(-1),
            ],
        ),
        // Valid referenced eye_refinement.
        record(
            2,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Str("grid ".into()),
                Token::Long(2),
                Token::Str("ntol".into()),
                Token::Double(11.25),
                Token::Str("end_fields".into()),
            ],
        ),
        // Valid but unreferenced: must not emit.
        record(
            3,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Str("grid ".into()),
                Token::Long(2),
                Token::Str("end_fields".into()),
            ],
        ),
        // Referenced by a second attribute, but missing end_fields sentinel.
        record(
            4,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(5),
                Token::Ref(-1),
            ],
        ),
        record(
            5,
            "eye_refinement",
            vec![Token::Ref(-1), Token::Str("grid ".into()), Token::Long(2)],
        ),
        // Referenced by a third attribute, but odd key/value count.
        record(
            6,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(7),
                Token::Ref(-1),
            ],
        ),
        record(
            7,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Str("grid ".into()),
                Token::Str("end_fields".into()),
            ],
        ),
        // Referenced by a fourth attribute, but non-string key.
        record(
            8,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(9),
                Token::Ref(-1),
            ],
        ),
        record(
            9,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Long(1),
                Token::Long(2),
                Token::Str("end_fields".into()),
            ],
        ),
        // Valid pre-700 unprefixed counted-string form (with padded length 5 for "grid").
        record(
            10,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(11),
                Token::Ref(-1),
            ],
        ),
        record(
            11,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Long(5),
                Token::Ident("grid".into()),
                Token::Long(2),
                Token::Long(10),
                Token::Ident("end_fields".into()),
            ],
        ),
        // Rejected: trailing token after end_fields.
        record(
            12,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(13),
                Token::Ref(-1),
            ],
        ),
        record(
            13,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Str("end_fields".into()),
                Token::Long(0),
            ],
        ),
        // Rejected: unprefixed length smaller than identifier length.
        record(
            14,
            "ref_vt-eye-attrib",
            vec![
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(-1),
                Token::Ref(0),
                Token::Ref(15),
                Token::Ref(-1),
            ],
        ),
        record(
            15,
            "eye_refinement",
            vec![
                Token::Ref(-1),
                Token::Long(3),
                Token::Ident("grid".into()),
                Token::Long(2),
                Token::Long(10),
                Token::Ident("end_fields".into()),
            ],
        ),
    ];
    let mut brep = AsmBrep::default();
    let emitted = emit_attributes(&mut brep, &records, &[(0, R_EMITTED_BODY)]);
    assert_eq!(emitted, FastSet::from_iter([1, 2, 4, 6, 8, 10, 11, 12, 14]));
    let eye_attrs: Vec<_> = brep
        .attributes
        .iter()
        .filter(|attr| attr.name == "eye_refinement")
        .collect();
    assert_eq!(eye_attrs.len(), 2);
    assert_eq!(eye_attrs[0].id.as_str(), "f3d:brep:attribute#2");
    assert_eq!(eye_attrs[0].target.entity, AttributeTarget::Document);
    assert_eq!(
        eye_attrs[0].values,
        vec![
            Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
            Some(AttributeValue::String("grid ".into())),
            Some(AttributeValue::Integer(2)),
            Some(AttributeValue::String("ntol".into())),
            Some(AttributeValue::float(11.25).expect("finite")),
            Some(AttributeValue::String("end_fields".into())),
        ]
    );
    assert_eq!(eye_attrs[1].id.as_str(), "f3d:brep:attribute#11");
    assert_eq!(eye_attrs[1].target.entity, AttributeTarget::Document);
    assert_eq!(
        eye_attrs[1].values,
        vec![
            Some(AttributeValue::Reference("f3d:brep:entity#-1".into())),
            Some(AttributeValue::Integer(5)),
            Some(AttributeValue::String("grid".into())),
            Some(AttributeValue::Integer(2)),
            Some(AttributeValue::Integer(10)),
            Some(AttributeValue::String("end_fields".into())),
        ]
    );
}
