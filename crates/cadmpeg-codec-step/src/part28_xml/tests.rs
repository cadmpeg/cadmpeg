// SPDX-License-Identifier: Apache-2.0
//! Tests for the opt-in ISO 10303-28 Part 28 XML adapter.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;

use super::{
    decode_part28_xml, write_part28_xml, Part28XmlError, Part28XmlLimits, Part28XmlProfile,
    PART28_ED2_COMMON_NS, PART28_ED2_EDITION,
};
use crate::dialect::StepSchema;
use crate::options::StepWriteOptions;
use crate::StepCodec;

fn translate(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("translation transform")
}

/// Builds a two-occurrence AP242 assembly (two placed instances of a unit cube).
fn two_occurrence_assembly_ir() -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    let part_id =
        ProductDefinitionId::mint("test:part28:product-definition#cube").expect("part id");
    let asm_id = ProductDefinitionId::mint("test:part28:product-definition#asm").expect("asm id");
    let occ1_id = OccurrenceId::mint("test:part28:occurrence#occ-1").expect("occ 1");
    let occ2_id = OccurrenceId::mint("test:part28:occurrence#occ-2").expect("occ 2");

    let mut part_def = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part_def.kind = Some(ProductDefinitionKind::Part);
    part_def.source_name = Some("CubePart".to_owned());
    part_def.label = Some("CubePart".to_owned());
    for body in &ir.geometry.bodies {
        part_def.bodies.push(body.id.clone());
    }

    let mut asm_def = ProductDefinition::new(asm_id, Storage::Embedded);
    asm_def.kind = Some(ProductDefinitionKind::Assembly);
    asm_def.source_name = Some("TwoOccAssembly".to_owned());
    asm_def.label = Some("TwoOccAssembly".to_owned());
    asm_def.occurrences.push(occ1_id.clone());
    asm_def.occurrences.push(occ2_id.clone());

    let t1 = Transform::identity();
    let t2 = translate(10.0, 20.0, 30.0);

    ir.model.product_definitions = vec![part_def, asm_def];
    ir.model.occurrences = vec![
        Occurrence::new(occ1_id, part_id.clone(), Some(t1)),
        Occurrence::new(occ2_id, part_id, Some(t2)),
    ];
    ir.finalize();
    ir
}

fn assembly_summary(ir: &CadIr) -> (usize, usize, Vec<[f64; 3]>) {
    let mut translations: Vec<[f64; 3]> = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occ| occ.transform)
        .map(|t| {
            let rows = t.affine_rows();
            [rows[0][3], rows[1][3], rows[2][3]]
        })
        .collect();
    translations.sort_by(|a, b| {
        a[0].total_cmp(&b[0])
            .then_with(|| a[1].total_cmp(&b[1]))
            .then_with(|| a[2].total_cmp(&b[2]))
    });
    (
        ir.model.product_definitions.len(),
        ir.model.occurrences.len(),
        translations,
    )
}

fn assert_vec3_eq(actual: [f64; 3], expected: [f64; 3], label: &str) {
    for i in 0..3 {
        assert!(
            (actual[i] - expected[i]).abs() < 1e-9,
            "{label}[{i}]: actual {} != expected {}",
            actual[i],
            expected[i]
        );
    }
}

fn matched_part21_bytes(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::export::write_step(
        ir,
        &mut bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("export matched Part 21");
    bytes
}

fn decode_part21_ir(bytes: &[u8]) -> CadIr {
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode matched Part 21");
    let ir = decoded.ir().clone();
    crate::test_support::assert_valid(&ir);
    ir
}

fn wrap_p28(attrs: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <iso_10303_28 {attrs}>\n\
         <header><name>test</name></header>\n\
         <uos id=\"uos1\" configuration=\"default\">\n{body}\n</uos>\n\
         </iso_10303_28>\n"
    )
}

fn default_attrs() -> String {
    let p = Part28XmlProfile::ap242_ed3();
    format!(
        "xmlns=\"{}\" xmlns:ap=\"{}\" configuration=\"{}\" edition=\"{}\" schema=\"{}\" schema_oid=\"{}\" xml_schema=\"{}\"",
        p.common_namespace,
        p.schema_namespace,
        p.configuration,
        p.part28_edition,
        p.express_schema,
        p.schema_oid,
        p.xml_schema_id
    )
}

#[test]
fn default_step_codec_still_refuses_part28_control_and_written_xml() {
    let codec = StepCodec::default();
    let control = include_bytes!("../parse/tests/data/ce03_part28_ap242.xml");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, control),
        Confidence::Medium
    );
    let err = codec
        .decode(&mut Cursor::new(control), &DecodeOptions::default())
        .expect_err("default codec must refuse Part 28 control");
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::UnsupportedDialect { .. })
    ));

    // Opt-in adapter also rejects the terse recognition-only control.
    let profile = Part28XmlProfile::ap242_ed3();
    let err = decode_part28_xml(control, &profile, &Part28XmlLimits::default())
        .expect_err("recognition control is not bound to ed-2 profile");
    assert!(matches!(err, Part28XmlError::UnsupportedRootElement { .. }));

    // Real written two-occurrence assembly is still refused by default StepCodec.
    let ir = two_occurrence_assembly_ir();
    let xml = write_part28_xml(&ir, &profile, &StepWriteOptions::default()).expect("write p28");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, &xml),
        Confidence::Medium
    );
    let err = codec
        .decode(&mut Cursor::new(&xml), &DecodeOptions::default())
        .expect_err("default codec must refuse written Part 28 XML");
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::UnsupportedDialect { .. })
    ));
}

#[test]
fn two_occurrence_assembly_matches_part21_and_round_trips_5mm_move() {
    let profile = Part28XmlProfile::ap242_ed3();
    let opts = StepWriteOptions::default();
    let base_ir = two_occurrence_assembly_ir();

    let p21_bytes = matched_part21_bytes(&base_ir);
    let p21_ir = decode_part21_ir(&p21_bytes);

    let xml_bytes = write_part28_xml(&base_ir, &profile, &opts).expect("write Part 28 XML");
    let xml_ir =
        decode_part28_xml(&xml_bytes, &profile, &Part28XmlLimits::default()).expect("decode p28");
    crate::test_support::assert_valid(&xml_ir);

    // Check source provenance records opt-in Part 28 binding metadata.
    let source = xml_ir.source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("part28_edition").map(String::as_str),
        Some(PART28_ED2_EDITION)
    );
    assert_eq!(
        source.attributes.get("part28_profile").map(String::as_str),
        Some(profile.profile_id.as_str())
    );
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "step:part28-xml"
    );

    // Graph parity with matched Part 21 fixture.
    let (p21_defs, p21_occs, p21_t) = assembly_summary(&p21_ir);
    let (xml_defs, xml_occs, xml_t) = assembly_summary(&xml_ir);
    assert_eq!(xml_defs, p21_defs);
    assert_eq!(xml_occs, p21_occs);
    assert_eq!(xml_t.len(), p21_t.len());
    for (idx, (actual, expected)) in xml_t.iter().zip(&p21_t).enumerate() {
        assert_vec3_eq(*actual, *expected, &format!("occ[{idx}]"));
    }
    assert_eq!(xml_ir.geometry.bodies.len(), p21_ir.geometry.bodies.len());
    assert_eq!(xml_ir.geometry.faces.len(), p21_ir.geometry.faces.len());

    // Move second occurrence by +5 mm in X, write back in Part 28 XML, re-read.
    let mut moved = xml_ir.clone();
    let mut moved_idx = None;
    for (idx, occ) in moved.model.occurrences.iter_mut().enumerate() {
        if let Some(t) = occ.transform {
            let rows = t.affine_rows();
            if (rows[0][3] - 10.0).abs() < 1e-6 {
                let updated = translate(rows[0][3] + 5.0, rows[1][3], rows[2][3]);
                occ.transform = Some(updated);
                moved_idx = Some(idx);
                break;
            }
        }
    }
    assert!(moved_idx.is_some(), "expected second occurrence at x=10");

    let rewritten = write_part28_xml(&moved, &profile, &opts).expect("rewrite moved p28");
    let reread = decode_part28_xml(&rewritten, &profile, &Part28XmlLimits::default())
        .expect("re-read moved p28");
    crate::test_support::assert_valid(&reread);

    let (_, _, reread_t) = assembly_summary(&reread);
    assert!(
        reread_t.iter().any(|v| (v[0] - 0.0).abs() < 1e-9
            && (v[1] - 0.0).abs() < 1e-9
            && (v[2] - 0.0).abs() < 1e-9),
        "first occurrence must stay at origin: {reread_t:?}"
    );
    assert!(
        reread_t.iter().any(|v| (v[0] - 15.0).abs() < 1e-9
            && (v[1] - 20.0).abs() < 1e-9
            && (v[2] - 30.0).abs() < 1e-9),
        "second occurrence must move by +5 mm to (15, 20, 30): {reread_t:?}"
    );
}

#[test]
fn rejects_duplicate_id_and_unresolved_ref_and_href() {
    let profile = Part28XmlProfile::ap242_ed3();
    let limits = Part28XmlLimits::default();

    let dup = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"i1\"><arg><str>a</str></arg><arg><list><real>0</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>\
         <ap:CARTESIAN_POINT id=\"i1\"><arg><str>b</str></arg><arg><list><real>1</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>",
    );
    assert_eq!(
        decode_part28_xml(dup.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::DuplicateId {
            id: "i1".to_owned()
        }
    );

    let bad_ref = wrap_p28(
        &default_attrs(),
        "<ap:AXIS2_PLACEMENT_3D id=\"i1\"><arg><str>p</str></arg><arg><entity ref=\"i999\"/></arg></ap:AXIS2_PLACEMENT_3D>",
    );
    assert_eq!(
        decode_part28_xml(bad_ref.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::UnresolvedReference {
            from_id: "i1".to_owned(),
            target: "i999".to_owned(),
        }
    );

    let bad_href = wrap_p28(
        &default_attrs(),
        "<ap:AXIS2_PLACEMENT_3D id=\"i1\"><arg><str>p</str></arg><arg><entity href=\"#missing\"/></arg></ap:AXIS2_PLACEMENT_3D>",
    );
    assert_eq!(
        decode_part28_xml(bad_href.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::UnresolvedReference {
            from_id: "i1".to_owned(),
            target: "#missing".to_owned(),
        }
    );
}

#[test]
fn rejects_wrong_configuration_schema_namespace_and_edition() {
    let profile = Part28XmlProfile::ap242_ed3();
    let limits = Part28XmlLimits::default();

    let wrong_cfg = wrap_p28(
        &default_attrs().replace("configuration=\"default\"", "configuration=\"custom\""),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_cfg.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::ConfigurationMismatch { .. }
    ));

    let wrong_schema = wrap_p28(
        &default_attrs().replace(&profile.express_schema, "CONFIG_CONTROL_DESIGN"),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_schema.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::SchemaMismatch { .. }
    ));

    let wrong_ns = wrap_p28(
        &default_attrs().replace(PART28_ED2_COMMON_NS, "urn:example:wrong"),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_ns.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::CommonNamespaceMismatch { .. }
    ));

    let wrong_schema_ns = wrap_p28(
        &default_attrs().replace(&profile.schema_namespace, "urn:oid:1.0.10303.442.1.1.4"),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_schema_ns.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::SchemaNamespaceMismatch { .. }
    ));

    let wrong_edition = wrap_p28(
        &default_attrs().replace(PART28_ED2_EDITION, "ISO-10303-28:ed-1"),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_edition.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::EditionMismatch { .. }
    ));

    let wrong_xml_schema = wrap_p28(
        &default_attrs().replace(&profile.xml_schema_id, "urn:example:wrong-xsd"),
        "",
    );
    assert!(matches!(
        decode_part28_xml(wrong_xml_schema.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::XmlSchemaMismatch { .. }
    ));

    assert!(matches!(
        Part28XmlProfile::for_ap242_edition(StepSchema::Ap214).unwrap_err(),
        Part28XmlError::UnsupportedProfile { .. }
    ));
}

#[test]
fn rejects_bo_model_and_domain_model_stpx_documents() {
    let profile = Part28XmlProfile::ap242_ed3();
    let limits = Part28XmlLimits::default();

    let bo = include_bytes!("../parse/tests/data/bm01_ap242_bo_model_ed2.stpx");
    assert!(matches!(
        decode_part28_xml(bo, &profile, &limits).unwrap_err(),
        Part28XmlError::AlternateXmlModel { .. }
    ));

    let dm = b"<?xml version='1.0'?><Uos xmlns='https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model'/>";
    assert!(matches!(
        decode_part28_xml(dm, &profile, &limits).unwrap_err(),
        Part28XmlError::AlternateXmlModel { .. }
    ));
}

#[test]
fn enforces_resource_depth_and_dtd_limits() {
    let profile = Part28XmlProfile::ap242_ed3();
    let valid_xml = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"i1\"><arg><str>o</str></arg><arg><list><real>0</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>",
    );

    let err = decode_part28_xml(
        valid_xml.as_bytes(),
        &profile,
        &Part28XmlLimits {
            max_bytes: 16,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Part28XmlError::ByteLimitExceeded { .. }));

    let err = decode_part28_xml(
        valid_xml.as_bytes(),
        &profile,
        &Part28XmlLimits {
            max_entities: 0,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Part28XmlError::EntityLimitExceeded { .. }));

    let err = decode_part28_xml(
        valid_xml.as_bytes(),
        &profile,
        &Part28XmlLimits {
            max_aggregate_len: 2,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Part28XmlError::AggregateLimitExceeded { .. }));

    let err = decode_part28_xml(
        valid_xml.as_bytes(),
        &profile,
        &Part28XmlLimits {
            max_nesting_depth: 3,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Part28XmlError::NestingDepthExceeded { .. }));

    let dtd = "<?xml version=\"1.0\"?><!DOCTYPE foo [<!ENTITY lol \"bomb\">]><iso_10303_28/>";
    assert_eq!(
        decode_part28_xml(dtd.as_bytes(), &profile, &Part28XmlLimits::default()).unwrap_err(),
        Part28XmlError::DtdOrEntityExpansionForbidden
    );

    let chain_xml = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"i1\"><arg><str>a</str></arg><arg><list><real>0</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>\
         <ap:AXIS2_PLACEMENT_3D id=\"i2\"><arg><str>b</str></arg><arg><entity ref=\"i1\"/></arg><arg><omitted/></arg><arg><omitted/></arg></ap:AXIS2_PLACEMENT_3D>\
         <ap:SHAPE_REPRESENTATION id=\"i3\"><arg><str>c</str></arg><arg><list><entity ref=\"i2\"/></list></arg><arg><omitted/></arg></ap:SHAPE_REPRESENTATION>",
    );
    let err = decode_part28_xml(
        chain_xml.as_bytes(),
        &profile,
        &Part28XmlLimits {
            max_ref_depth: 1,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Part28XmlError::ReferenceDepthExceeded { .. }));
}

#[test]
fn supports_href_entity_references() {
    let profile = Part28XmlProfile::ap242_ed3();
    let xml = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"origin\"><arg><str>origin</str></arg><arg><list><real>0</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>\
         <ap:AXIS2_PLACEMENT_3D id=\"place\"><arg><str>p</str></arg><arg><entity href=\"#origin\"/></arg><arg><omitted/></arg><arg><omitted/></arg></ap:AXIS2_PLACEMENT_3D>",
    );
    let ir = decode_part28_xml(xml.as_bytes(), &profile, &Part28XmlLimits::default())
        .expect("href reference resolves");
    assert_eq!(
        ir.source.unwrap().attributes["part28_configuration"],
        "default"
    );
}

#[test]
fn text_without_an_xml_form_is_refused() {
    let options = StepWriteOptions {
        author: "first\u{1}last".to_owned(),
        ..StepWriteOptions::default()
    };
    let written = write_part28_xml(
        &two_occurrence_assembly_ir(),
        &Part28XmlProfile::ap242_ed3(),
        &options,
    );
    assert!(matches!(written, Err(Part28XmlError::Codec { .. })));
}

#[test]
fn header_text_is_written_as_text_and_not_as_part21_escapes() {
    let options = StepWriteOptions {
        author: "Zo\u{eb}'s \\ desk".to_owned(),
        ..StepWriteOptions::default()
    };
    let written = write_part28_xml(
        &two_occurrence_assembly_ir(),
        &Part28XmlProfile::ap242_ed3(),
        &options,
    )
    .expect("write Part 28 XML");
    let text = String::from_utf8(written).expect("XML is UTF-8");
    assert!(text.contains("<author>Zo\u{eb}'s \\ desk</author>"));
}

#[test]
fn rejects_truncated_xml_and_invalid_hex_without_panicking() {
    let profile = Part28XmlProfile::ap242_ed3();
    let limits = Part28XmlLimits::default();
    let valid = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"i1\"><arg><str>o</str></arg><arg><list><real>0</real><real>0</real><real>0</real></list></arg></ap:CARTESIAN_POINT>",
    );
    let trimmed = valid.trim_end();
    for prefix_len in [0, 1, 8, trimmed.len() / 2, trimmed.len() - 1] {
        let err = decode_part28_xml(&trimmed.as_bytes()[..prefix_len], &profile, &limits)
            .expect_err("truncated XML must fail");
        assert!(
            matches!(err, Part28XmlError::MalformedXml { .. }),
            "prefix_len={prefix_len}: unexpected error {err:?}"
        );
    }
    let bad_hex = wrap_p28(
        &default_attrs(),
        "<ap:CARTESIAN_POINT id=\"i1\"><arg><raw_str>ZZ</raw_str></arg></ap:CARTESIAN_POINT>",
    );
    assert!(matches!(
        decode_part28_xml(bad_hex.as_bytes(), &profile, &limits).unwrap_err(),
        Part28XmlError::InvalidValue { .. }
    ));
}
