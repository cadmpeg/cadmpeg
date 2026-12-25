// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::{wire, EditableDecodeResult};

use cadmpeg_asm::dialect::DECLARED_SAVE_FORMAT_MAJOR;
use cadmpeg_core::decode::{
    ArenaClass, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, View,
};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::ids::IdentityKey;

mod assembly_losses;
mod native_admission;
mod pmdc_versions;
mod presentation_admission;
mod property_admission;

use super::{built_in_property_name, known_property_set_fmtid, preview_bytes, MetadataProjection};
use crate::loss::InventorLossCode;
use crate::native::{DatabaseIssueRecord, DatabaseRecord, VersionTupleRecord};
use crate::property_set::{Property, PropertyValue};
use crate::test_support::test_fixtures::{
    acis_kernel_stream, acis_sphere_kernel_stream, fixture, primary_envelope_fixture,
    primary_envelope_fixture_with, primary_envelope_fixture_with_design,
    primary_envelope_fixture_with_drawing, primary_envelope_fixture_with_kernel,
    EnvelopeDeclarations,
};
use crate::InventorCodec;
use cadmpeg_container::property_set::value::{StoredText, Value, CODE_PAGE_UTF16};
use cadmpeg_container::property_set::SUMMARY_INFORMATION;

fn validation_findings(ir: &cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("validation context");
    crate::validate::validate_native(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        ir,
    )
    .expect("validation fits service policy")
}

#[test]
fn built_in_properties_are_selected_by_embedded_set_identity() {
    assert_eq!(
        built_in_property_name("Design Tracking Properties", 5),
        Some("Part Number")
    );
    assert_eq!(
        built_in_property_name("Inventor Summary Information", 17),
        Some("Thumbnail")
    );
    assert!(known_property_set_fmtid("Design Tracking Properties").is_some());
    assert!(built_in_property_name("Unknown Set", 5).is_none());
}

#[test]
fn document_properties_come_from_root_property_set_streams() {
    assert!(crate::property_set::is_property_set_name(
        "\u{5}SummaryInformation"
    ));
    assert!(!crate::property_set::is_property_set_name(
        "FBx/\u{5}SummaryInformation"
    ));
    assert!(!crate::property_set::is_property_set_name(
        "CacheGraphics/\u{5}DocumentSummaryInformation"
    ));
    assert!(!crate::property_set::is_property_set_name(
        "SummaryInformation"
    ));
}

#[test]
fn flat_pattern_extent_text_is_a_property_under_its_own_name() {
    assert_eq!(
        built_in_property_name("Design Tracking Properties", 68),
        Some("Flat Pattern Width")
    );
    assert_eq!(
        built_in_property_name("Design Tracking Properties", 69),
        Some("Flat Pattern Length")
    );
    assert_eq!(
        built_in_property_name("Design Tracking Properties", 70),
        Some("Flat Pattern Area")
    );
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking");
    let mut projection = MetadataProjection::default();
    projection.consider(
        &tracking,
        &property_key(63),
        Some("Flat Pattern Extents Width"),
        &property(63, 5, Value::Float(1.5), "1.5"),
    );
    consider(
        &mut projection,
        &tracking,
        68,
        Some("Flat Pattern Width"),
        "15 mm",
    );
    assert_eq!(
        named(&projection),
        [
            (
                "Flat Pattern Extents Width",
                AttributeValue::float(1.5).expect("finite width")
            ),
            ("Flat Pattern Width", text("15 mm")),
        ]
    );
    assert_eq!(projection.unmapped, 0);
}

fn property_key(id: u32) -> IdentityKey {
    IdentityKey::from(7_u32).dash(id)
}

fn consider(
    projection: &mut MetadataProjection,
    fmtid: &[u8; 16],
    id: u32,
    name: Option<&str>,
    value: &str,
) {
    let stored = Value::Text(StoredText {
        view: View::over_retained(&[]),
        code_page: CODE_PAGE_UTF16,
    });
    projection.consider(
        fmtid,
        &property_key(id),
        name,
        &property(id, 31, stored, value),
    );
}

fn property<'a>(id: u32, type_code: u16, value: Value<'a>, scalar: &str) -> Property<'a> {
    Property {
        id,
        name: None,
        value: PropertyValue::Typed { type_code, value },
        scalar: Some(scalar.to_owned()),
        raw: View::over_retained(&[]),
    }
}

fn text(value: &str) -> AttributeValue {
    AttributeValue::String(value.to_owned())
}

fn named(projection: &MetadataProjection) -> Vec<(&str, AttributeValue)> {
    projection
        .named
        .iter()
        .map(|property| (property.name.as_str(), property.value.clone()))
        .collect()
}

#[test]
fn metadata_projection_selects_summary_fields_by_fmtid_and_id() {
    let summary = known_property_set_fmtid("Inventor Summary Information").expect("summary fmtid");
    let document =
        known_property_set_fmtid("Inventor Document Summary Information").expect("document fmtid");
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking fmtid");
    let control = known_property_set_fmtid("Design Tracking Control").expect("control fmtid");
    let custom =
        known_property_set_fmtid("Inventor User Defined Properties").expect("custom fmtid");
    let mut projection = MetadataProjection::default();
    let set = "Inventor Summary Information";
    for (fmtid, id, name, value) in [
        (&tracking, 5, Some("Part Number"), "P-1"),
        (&tracking, 5, Some("Part Number"), "P-1"),
        (&summary, 2, Some("Title"), "Bracket"),
        (&summary, 4, Some("Author"), "Ada"),
        (&document, 2, Some("Category"), "Frame"),
        (&tracking, 29, Some("Description"), "angle"),
        (&tracking, 41, Some("Designer"), "Grace"),
        (&summary, 6, Some("Comments"), "note"),
        (&tracking, 32, Some("Document Type"), "assembly"),
        (&custom, 2, Some("Part Number"), "CUSTOM"),
        (&custom, 3, Some("Title"), "Other"),
        (&custom, 4, Some("Inspector"), "Q7"),
        (&summary, 1, Some("Code Page"), "1200"),
        (&summary, 255, Some("Property Set Name"), set),
        (&summary, 0x8000_0000, None, "1033"),
        (&control, 18, None, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        (&control, 21, None, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
    ] {
        consider(&mut projection, fmtid, id, name, value);
    }
    assert_eq!(projection.part_number.as_deref(), Some("P-1"));
    assert_eq!(projection.title.as_deref(), Some("Bracket"));
    assert_eq!(projection.author.as_deref(), Some("Ada"));
    assert_eq!(projection.category.as_deref(), Some("Frame"));
    assert_eq!(projection.description.as_deref(), Some("angle"));
    assert_eq!(projection.unmapped, 0);
    assert_eq!(
        named(&projection),
        [
            ("Designer", text("Grace")),
            ("Comments", text("note")),
            ("Document Type", text("assembly")),
            ("Part Number", text("CUSTOM")),
            ("Title", text("Other")),
            ("Inspector", text("Q7")),
        ]
    );
}

#[test]
fn a_summary_field_with_two_values_is_unset_and_counted_once() {
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking fmtid");
    let mut projection = MetadataProjection::default();
    for value in ["P-1", "P-2", "P-3"] {
        consider(&mut projection, &tracking, 5, Some("Part Number"), value);
    }
    assert_eq!(projection.part_number, None);
    assert_eq!(projection.unmapped, 1);
}

#[test]
fn a_property_without_a_name_is_counted_and_leaves_the_summary_fields() {
    let mut projection = MetadataProjection::default();
    consider(&mut projection, &SUMMARY_INFORMATION, 2, None, "Windows");
    consider(&mut projection, &[0; 16], 70, None, "12 mm");
    assert_eq!(projection.title, None);
    assert!(projection.named.is_empty());
    assert_eq!(projection.unmapped, 2);
}

#[test]
fn a_named_property_keeps_each_different_value() {
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking fmtid");
    let mut projection = MetadataProjection::default();
    for value in ["Steel", "Aluminum", "Steel"] {
        consider(&mut projection, &tracking, 20, Some("Material"), value);
    }
    assert_eq!(
        named(&projection),
        [("Material", text("Steel")), ("Material", text("Aluminum"))]
    );
    assert_eq!(projection.unmapped, 0);
}

#[test]
fn a_document_without_a_root_product_holds_its_named_properties() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking fmtid");
    let document =
        known_property_set_fmtid("Inventor Document Summary Information").expect("document fmtid");
    for (kind, target, unmapped) in [
        (
            super::DocumentKind::Part,
            AttributeTarget::ProductDefinition(super::root_product_id()),
            0,
        ),
        (super::DocumentKind::Unknown, AttributeTarget::Document, 1),
    ] {
        let mut metadata = MetadataProjection::default();
        consider(&mut metadata, &tracking, 41, Some("Designer"), "Grace");
        consider(&mut metadata, &document, 2, Some("Category"), "Frame");
        let mut ir = cadmpeg_ir::CadIr::empty();
        super::project_document_properties(&ctx, &mut ir, &kind, &mut metadata, &mut 0)
            .expect("the properties are stated");
        let [attribute] = ir.model.attributes.as_slice() else {
            panic!("one attribute: {:#?}", ir.model.attributes);
        };
        assert_eq!(attribute.name, "Designer");
        assert_eq!(attribute.values, [Some(text("Grace"))]);
        assert_eq!(attribute.target, target.into());
        assert_eq!(metadata.unmapped, unmapped);
    }
}

#[test]
fn a_number_and_its_text_are_different_values_of_a_named_property() {
    let mut projection = MetadataProjection::default();
    consider(&mut projection, &[0; 16], 2, Some("Revision"), "1");
    projection.consider(
        &[0; 16],
        &property_key(3),
        Some("Revision"),
        &property(3, 3, Value::Signed(1), "1"),
    );
    assert_eq!(
        named(&projection),
        [
            ("Revision", text("1")),
            ("Revision", AttributeValue::Integer(1))
        ]
    );
}

#[test]
fn named_properties_are_attributes_of_the_root_definition() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut projection = MetadataProjection::default();
    consider(&mut projection, &[0; 16], 99, Some("Inspector"), "Q7");
    let mut ir = cadmpeg_ir::CadIr::empty();
    super::project_document_properties(
        &ctx,
        &mut ir,
        &super::DocumentKind::Part,
        &mut projection,
        &mut 0,
    )
    .expect("one attribute fits the service policy");
    let [attribute] = ir.model.attributes.as_slice() else {
        panic!("one property is one attribute");
    };
    assert_eq!(attribute.id.as_str(), "inventor:property:attribute#7-99");
    assert_eq!(
        attribute.target,
        AttributeTarget::ProductDefinition(super::root_product_id()).into()
    );
    assert_eq!(attribute.name, "Inspector");
    assert_eq!(attribute.values, [Some(text("Q7"))]);
}

#[test]
fn metadata_attribute_records_the_title() {
    let projection = MetadataProjection {
        title: Some("Drawing".into()),
        author: Some("Ada".into()),
        ..MetadataProjection::default()
    };
    let mut attributes = std::collections::BTreeMap::new();
    projection.apply_attributes(&mut attributes);
    assert_eq!(attributes.get("title").map(String::as_str), Some("Drawing"));
    assert_eq!(attributes.get("author").map(String::as_str), Some("Ada"));
}

#[test]
fn root_product_puts_the_summary_title_on_the_title_field() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projection = MetadataProjection {
        title: Some("Bracket".into()),
        description: Some("angle".into()),
        part_number: Some("P-1".into()),
        category: Some("Frame".into()),
        ..MetadataProjection::default()
    };
    let mut admitted = 0;
    let product = super::project_root_product(
        &ctx,
        &crate::rse::DocumentKind::Part,
        &projection,
        0,
        &mut admitted,
    )
    .expect("product");
    assert_eq!(product.title.as_deref(), Some("Bracket"));
    assert_eq!(product.description.as_deref(), Some("angle"));
    assert_eq!(product.part_number.as_deref(), Some("P-1"));
    assert_eq!(
        product.bom_properties,
        std::collections::BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("Category"),
            "Frame".to_owned()
        )])
    );
    assert!(product.source_name.is_none());
    assert!(product.label.is_none());
}

#[test]
fn inventor_clipboard_preview_requires_matching_png_dimensions() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&8_u16.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&5_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    bytes.extend_from_slice(&4_u32.to_be_bytes());
    bytes.extend_from_slice(&5_u32.to_be_bytes());
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic preview fits policy");
    let value = PropertyValue::Typed {
        type_code: 0x0047,
        value: Value::Clipboard {
            format: u32::MAX,
            data: root,
        },
    };
    assert_eq!(
        preview_bytes(&value).map(|(_, media)| media),
        Some("image/png")
    );

    bytes[8..10].copy_from_slice(&6_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic preview fits policy");
    let value = PropertyValue::Typed {
        type_code: 0x0047,
        value: Value::Clipboard {
            format: u32::MAX,
            data: root,
        },
    };
    assert!(preview_bytes(&value).is_none());
}

#[test]
fn decode_distinguishes_container_only_from_untransferred_geometry() {
    let source = fixture(true);
    let decoded = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&source),
            &DecodeOptions::default(),
        )
        .expect("synthetic Inventor container decodes structurally");
    assert_eq!(decoded.report().format(), "inventor");
    assert!(!decoded.report().container_only());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == InventorLossCode::GeometryKernelCarrierNotTransferred.kind()));
    let native_findings = validation_findings(decoded.ir());
    assert_eq!(native_findings.len(), 1, "{native_findings:#?}");
    // The structural fixture has no readable registry body. The schema-31
    // grammar is applied to it regardless of what the `RSeDb` streams declared,
    // so what is reported is where that attempt stopped, not a version verdict.
    assert!(
        native_findings[0].message.contains("segment count"),
        "{native_findings:#?}"
    );
    let options = DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let container_only = EditableDecodeResult::from(
        InventorCodec
            .decode(&mut std::io::Cursor::new(source), &options)
            .expect("container-only Inventor decode succeeds"),
    );
    assert_eq!(
        container_only
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            InventorLossCode::SourceDialectUnverified.kind(),
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
        ]
    );
    // The fixture declares no database dialect and has an empty registry stream.
    assert!(container_only.report().losses[1]
        .message
        .contains("RSeSegInfo"));
    assert!(container_only.report().losses[1]
        .message
        .contains("segment count"));
    let namespace = container_only
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor native namespace exists");
    let bulk = namespace
        .arena_as::<crate::native::SegmentBulkRecord>("segment_bulk")
        .expect("container-only bulk records retain their outer envelopes");
    assert!(bulk.iter().all(|record| {
        matches!(
            record.records,
            crate::native::SegmentBulkFrame::Unavailable { .. }
        )
    }));
    let retained = container_only.source_fidelity().retained_records();
    assert_eq!(retained.len(), 1);
    let registry = retained
        .values()
        .next()
        .expect("the given-up registry source");
    assert_eq!(registry.stream(), "inventor:RSeStorage/RSeSegInfo");
    assert_eq!(registry.byte_len(), 0);
}

#[test]
fn design_records_project_from_design_depth() {
    let source = primary_envelope_fixture_with_design(
        &acis_sphere_kernel_stream(21_800),
        &crate::design::ratio_parameter_records(),
    );
    let decode = |depth: DecodeDepth| {
        InventorCodec
            .decode(
                &mut std::io::Cursor::new(&source),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("synthetic design envelope decodes")
    };
    let full = decode(DecodeDepth::Design);
    let design = decode(DecodeDepth::Design);
    let geometry = decode(DecodeDepth::Geometry);
    let container = decode(DecodeDepth::Container);

    assert_eq!(full.report().depth(), DecodeDepth::Design);
    let [parameter] = full.ir().design.parameters.as_slice() else {
        panic!(
            "one projected parameter: {:#?}",
            full.ir().design.parameters
        )
    };
    assert_eq!(
        parameter
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("ratio")
    );
    assert_eq!(full.ir().geometry.faces.len(), 1);

    assert_eq!(design.report().depth(), DecodeDepth::Design);
    assert_eq!(design.ir().scope(), DecodeDepth::Design.scope());
    assert_eq!(design.ir().design.parameters, full.ir().design.parameters);

    // A geometry request stops before design projection: the same geometry,
    // no design records.
    assert_eq!(geometry.report().depth(), DecodeDepth::Geometry);
    assert_eq!(geometry.ir().scope(), DecodeDepth::Geometry.scope());
    assert_eq!(geometry.ir().populated_arena(ArenaClass::Design), None);
    assert!(geometry.ir().design.parameters.is_empty());
    assert_eq!(geometry.ir().geometry.faces, full.ir().geometry.faces);

    assert_eq!(container.report().depth(), DecodeDepth::Container);
    assert_eq!(container.ir().scope(), DecodeDepth::Container.scope());
    assert_eq!(container.ir().populated_arena(ArenaClass::Design), None);
    let native = container
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor namespace");
    assert_eq!(
        native
            .arena_as::<crate::design::PmDcParameter>("pm_dc_parameters")
            .expect("native parameter arena")
            .len(),
        1,
        "the native record survives the container decode"
    );
    assert_eq!(
        container.ir().geometry,
        cadmpeg_ir::document::Topology::default(),
        "a container decode holds no geometry record"
    );
    assert_eq!(
        container.ir().model,
        cadmpeg_ir::document::Model::default(),
        "a container decode holds no model record"
    );

    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(
        &InventorCodec,
        &[("design", source.clone())],
    );
    assert_eq!(summary.cut, 1, "{summary:?}");
}

#[test]
fn metre_parameters_take_the_unit_their_magnitude_states() {
    let source = primary_envelope_fixture_with_design(
        &acis_sphere_kernel_stream(21_800),
        &crate::design::metre_parameter_records(0.001, 0.5),
    );
    let result = InventorCodec
        .decode(
            &mut std::io::Cursor::new(&source),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("synthetic metre parameter decodes");
    let [parameter] = result.ir().design.parameters.as_slice() else {
        panic!(
            "one projected parameter: {:#?}",
            result.ir().design.parameters
        );
    };
    assert_eq!(
        parameter.unit,
        Some(cadmpeg_ir::design::units::Unit(vec![
            cadmpeg_ir::design::units::UnitFactor {
                symbol: cadmpeg_ir::design::units::UnitSymbol::Mm,
                power: std::num::NonZeroI8::new(1).expect("power one"),
            },
        ])),
        "0.001 metres is the millimetre"
    );
    assert_eq!(
        parameter.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(5.0).expect("five millimetres")
        ))
    );
}

#[test]
fn parameter_literals_state_the_value_of_their_unit_record() {
    for (records, expected) in [
        (
            crate::design::millimetre_parameter_records(0.15875),
            "1.5875[mm]",
        ),
        (
            crate::design::degree_parameter_records(std::f64::consts::FRAC_PI_2),
            "90[deg]",
        ),
    ] {
        let source =
            primary_envelope_fixture_with_design(&acis_sphere_kernel_stream(21_800), &records);
        let result = InventorCodec
            .decode(
                &mut std::io::Cursor::new(&source),
                &DecodeOptions {
                    demand: DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("synthetic unit parameter decodes");
        let [parameter] = result.ir().design.parameters.as_slice() else {
            panic!(
                "one projected parameter: {:#?}",
                result.ir().design.parameters
            );
        };
        assert_eq!(parameter_expression_text(parameter), expected);
    }
}

/// The canonical text of a projected parameter's neutral expression.
fn parameter_expression_text(parameter: &cadmpeg_ir::design::parameter::DesignParameter) -> String {
    use cadmpeg_ir::design::expr::{print, Expression, Neutral};
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) = &parameter.definition
    else {
        panic!("neutral expression: {:#?}", parameter.definition);
    };
    print(tree).expect("canonical expression").text
}

#[test]
fn drawing_records_are_delivered_at_geometry_depth() {
    let source = primary_envelope_fixture_with_drawing(
        &acis_sphere_kernel_stream(21_800),
        &[([0x71; 16], vec![0_u8; 8])],
    );
    let decode = |depth: DecodeDepth| {
        InventorCodec
            .decode(
                &mut std::io::Cursor::new(&source),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("synthetic drawing envelope decodes")
    };
    let drawing = |result: &cadmpeg_ir::codec::DecodeResult| {
        let records = result
            .ir()
            .native
            .namespace_any("inventor")
            .expect("Inventor namespace")
            .arenas()
            .iter()
            .filter(|(name, _)| name.as_str().starts_with("drawing_"))
            .map(|(name, records)| (name.as_str().to_owned(), records.clone()))
            .collect::<Vec<_>>();
        let losses = result
            .report()
            .losses
            .iter()
            .map(|loss| (loss.code.to_string(), loss.message.clone()))
            .filter(|(code, _)| code.starts_with("inventor/drawing."))
            .collect::<Vec<_>>();
        (records, losses)
    };
    let geometry = decode(DecodeDepth::Geometry);
    let design = decode(DecodeDepth::Design);

    assert_eq!(geometry.report().depth(), DecodeDepth::Geometry);
    let (records, losses) = drawing(&geometry);
    assert!(
        losses
            .iter()
            .any(|(code, _)| code == "inventor/drawing.native-only"),
        "{losses:?}"
    );
    assert_eq!((records, losses), drawing(&design));
}

#[test]
fn database_record_projects_schema_and_creation_and_save_versions() {
    let decoded = InventorCodec
        .decode(
            &mut std::io::Cursor::new(primary_envelope_fixture()),
            &DecodeOptions::default(),
        )
        .expect("primary envelope decodes");
    let native = decoded
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor namespace");
    let records = native
        .arena_as::<DatabaseRecord>("databases")
        .expect("database arena");
    let [record] = records.as_slice() else {
        panic!("one DatabaseRecord")
    };
    assert_eq!(record.schema, 31);
    assert_eq!(
        record.created_by,
        VersionTupleRecord {
            revision: 1,
            minor: 2,
            major: 24,
            state: "0405060708".into(),
        }
    );
    assert_eq!(
        record.saved_by,
        VersionTupleRecord {
            revision: 1,
            minor: 2,
            major: 25,
            state: "0405060708".into(),
        }
    );
    assert_eq!(record.created_filetime, 17);
    assert_eq!(record.saved_filetime, 18);
    assert_eq!(record.note, "synthetic primary document");
    assert!(native
        .arena_as::<DatabaseIssueRecord>("database_issues")
        .expect("database native arena")
        .is_empty());
}

#[test]
fn database_issues_preserve_the_unframed_database_instead_of_a_database_record() {
    let source =
        crate::test_support::test_fixtures::primary_envelope_fixture_with_broken_database();
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .expect("broken database does not prevent envelope decode");
    let native = decoded
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor namespace");
    assert!(native
        .arena_as::<DatabaseRecord>("databases")
        .expect("database native arena")
        .is_empty());
    let issues = native
        .arena_as::<DatabaseIssueRecord>("database_issues")
        .expect("database native arena");
    let [issue] = issues.as_slice() else {
        panic!("one database issue")
    };
    assert_eq!(issue.id, "inventor:rse:database-issue#v1");
    assert_eq!(issue.band, 1);
    assert!(issue.detail.contains("RSe database schema 31"));
    assert!(issue.detail.contains("did not frame it"));
    assert!(issue.detail.contains("creation version"));
}

#[test]
fn decodes_the_synthetic_primary_rse_envelope_end_to_end() {
    let source = primary_envelope_fixture();
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&InventorCodec, &source),
        Confidence::High
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .expect("synthetic primary Inventor envelope decodes");
    assert_eq!(decoded.report().format(), "inventor");
    assert_eq!(wire::coverage(decoded.report())["rse_storage_bands"], 1);
    assert_eq!(wire::coverage(decoded.report())["rse_databases"], 1);
    assert_eq!(wire::coverage(decoded.report())["rse_registry_entries"], 1);
    assert_eq!(wire::coverage(decoded.report())["rse_segment_pairs"], 1);
    assert_eq!(wire::coverage(decoded.report())["rse_segment_meta"], 1);
    assert_eq!(wire::coverage(decoded.report())["rse_records"], 1);
    assert_eq!(
        wire::coverage(decoded.report())["active_kernel_carriers"],
        1
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == InventorLossCode::GeometryKernelCarrierNotTransferred.kind()));

    let native = decoded
        .ir()
        .native
        .namespace_any("inventor")
        .expect("Inventor native namespace exists");
    let active = native
        .arena_as::<crate::native::ActiveCarrierRecord>("active_carrier")
        .expect("active carrier arena exists");
    assert_eq!(active.len(), 1);
    assert!(matches!(
        active[0],
        crate::native::ActiveCarrierRecord::Selected { .. }
    ));
    assert!(validation_findings(decoded.ir()).is_empty());
}

/// The `acis:` kernel layer one decode reported, with the losses beside it.
fn kernel_layer_of(bytes: &[u8]) -> (cadmpeg_core::dialect::DialectMatch, Vec<String>) {
    let decoded = InventorCodec
        .decode(
            &mut std::io::Cursor::new(bytes.to_vec()),
            &DecodeOptions::default(),
        )
        .expect("the save-format band degrades rather than refuses");
    let report = decoded.report();
    let layer = report
        .dialects()
        .as_ref()
        .expect("the report is classified")
        .iter()
        .find(|matched| matched.format() == "acis")
        .unwrap_or_else(|| panic!("a kernel layer, got {:#?}", report.dialects()))
        .clone();
    let codes = report
        .losses
        .iter()
        .map(|loss| format!("{:?}", loss.code))
        .collect::<Vec<_>>();
    (layer, codes)
}

#[test]
fn a_verified_acis_carrier_reports_its_band_admitted() {
    let bytes = primary_envelope_fixture_with_kernel(
        EnvelopeDeclarations::default(),
        &acis_kernel_stream(21_800),
    );
    let (layer, codes) = kernel_layer_of(&bytes);

    assert_eq!(layer.dialect().as_str(), "acis:save-format-218");
    assert_eq!(
        layer.admission(),
        &cadmpeg_core::dialect::Admission::Admitted
    );
    assert!(
        !codes.iter().any(|code| code.contains("dialect-unverified")),
        "{codes:?}"
    );
}

#[test]
fn binary_kernel_resabs_is_converted_from_centimetres() {
    let bytes = primary_envelope_fixture_with_kernel(
        EnvelopeDeclarations::default(),
        &acis_sphere_kernel_stream(21_800),
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("binary ACIS sphere decodes");
    let expected_resabs_mm = 0.000_01;
    assert!(
        (decoded.ir().tolerances.linear.get() - expected_resabs_mm).abs()
            <= f64::EPSILON * expected_resabs_mm
    );
}

#[test]
fn binary_kernel_metadata_recovery_preserves_geometry_and_valid_tolerance_peers() {
    let original = acis_sphere_kernel_stream(21_800);
    let decode = |kernel: &[u8]| {
        let bytes = primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), kernel);
        InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("independent kernel geometry survives unreadable metadata")
    };
    let expected = decode(&original);
    assert_eq!(expected.ir().geometry.faces.len(), 1);
    let mut cursor = 31; // ACIS BinaryFile fixed words; docs/layouts/asm.toml.
    let mut positions = Vec::new();
    for _ in 0..3 {
        positions.push(cursor + 2);
        cursor += 2 + usize::from(original[cursor + 1]);
    }
    for position in positions {
        let mut bytes = original.clone();
        bytes[position] = 0xff;
        let recovered = decode(&bytes);
        assert_eq!(recovered.ir().geometry, expected.ir().geometry);
        assert_eq!(recovered.ir().model, expected.ir().model);
        assert_eq!(recovered.ir().tolerances, expected.ir().tolerances);
        assert!(recovered
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == InventorLossCode::KernelHeaderMetadataUnresolved.kind()));
        assert!(validation_findings(recovered.ir()).is_empty());
    }
    for (offset, values) in [
        (
            cursor + 10,
            &[f64::NAN, f64::INFINITY, -1.0, 0.0, f64::MAX][..],
        ),
        (cursor + 19, &[f64::NAN, f64::INFINITY, -1.0, 0.0][..]),
    ] {
        for value in values {
            let mut bytes = original.clone();
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            let recovered = decode(&bytes);
            assert_eq!(recovered.ir().geometry, expected.ir().geometry);
            assert_eq!(recovered.ir().model, expected.ir().model);
            if offset == cursor + 10 {
                assert_eq!(
                    recovered.ir().tolerances.angular,
                    expected.ir().tolerances.angular
                );
            } else {
                assert_eq!(
                    recovered.ir().tolerances.linear,
                    expected.ir().tolerances.linear
                );
            }
            assert!(recovered
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == InventorLossCode::KernelHeaderToleranceUnresolved.kind()));
            assert!(validation_findings(recovered.ir()).is_empty());
        }
    }
}

#[test]
fn an_unverified_acis_carrier_is_read_and_marked() {
    // The band is not a gate: the carrier is framed and decoded, the kernel
    // layer says which grammar was substituted, and the recovery is charged.
    let bytes = primary_envelope_fixture_with_kernel(
        EnvelopeDeclarations::default(),
        &acis_kernel_stream(70_000),
    );
    let (layer, codes) = kernel_layer_of(&bytes);

    assert_eq!(layer.dialect().as_str(), "acis:save-format-binary-other");
    assert!(matches!(
        layer.admission(),
        cadmpeg_core::dialect::Admission::Unverified { .. }
    ));
    assert_eq!(
        layer.using(),
        Some(cadmpeg_core::dialect_id!("acis:save-format-218"))
    );
    assert_eq!(layer.declared()[DECLARED_SAVE_FORMAT_MAJOR], "700");
    assert!(
        codes
            .iter()
            .any(|code| { code.contains(InventorLossCode::KernelDialectUnverified.code()) }),
        "{codes:?}"
    );
}

#[test]
fn an_unverified_acis_carrier_recovers_the_same_solid_as_a_verified_one() {
    // The recovery is content, not a label: the same records under a band no
    // `acis:` row verifies decode into the same geometry the verified band
    // produces. An empty carrier would satisfy the admission assertions above
    // without reading anything, so this case carries real records.
    let decode = |save_format_version: u32| {
        let bytes = primary_envelope_fixture_with_kernel(
            EnvelopeDeclarations::default(),
            &acis_sphere_kernel_stream(save_format_version),
        );
        InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("the save-format band degrades rather than refuses")
    };

    let verified = decode(21_800);
    let unverified = decode(70_000);

    for (label, decoded) in [("verified", &verified), ("unverified", &unverified)] {
        assert!(decoded.report().geometry_transferred(), "{label}");
        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{label}");
        assert_eq!(decoded.ir().geometry.faces.len(), 1, "{label}");
        assert_eq!(decoded.ir().geometry.surfaces.len(), 1, "{label}");
    }
    assert_eq!(
        unverified.ir().geometry.surfaces,
        verified.ir().geometry.surfaces,
        "the substituted grammar read the same carriers"
    );

    // And the recovery is still declared: the unverified band charges, the
    // verified one does not.
    let charged = |decoded: &cadmpeg_ir::codec::DecodeResult| {
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == InventorLossCode::KernelDialectUnverified.kind())
    };
    assert!(charged(&unverified));
    assert!(!charged(&verified));
}

#[test]
fn an_undecoded_kernel_carrier_is_given_up_as_untyped_model_content() {
    let marks = |kernel: &[u8]| {
        let bytes = primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), kernel);
        let (_, _, fidelity) = InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("the part decodes")
            .into_parts();
        fidelity
            .retained_records()
            .iter()
            .map(|(id, record)| {
                (
                    id.as_str().to_owned(),
                    record.untyped().iter().copied().collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let sphere = acis_sphere_kernel_stream(21_800);
    assert!(marks(&sphere).is_empty());
    let given_up = marks(&sphere[..sphere.len() / 2]);
    assert_eq!(given_up.len(), 1);
    assert!(given_up[0].0.starts_with("inventor:source:part#"));
    assert_eq!(given_up[0].1, [cadmpeg_core::decode::ArenaClass::Model]);
}

#[test]
fn a_bound_colour_reaches_the_faces_of_the_current_geometry_and_of_each_state() {
    use cadmpeg_ir::topology::{Color, Face};
    let face = |id: &str| -> Face {
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": id, "shell": "inventor:brep:entity#1", "surface": "inventor:brep:entity#2",
            "sense": "forward", "loops": {"kind": "unspecified", "loops": []},
        }))
        .expect("face")
    };
    let topology = |ids: &[&str]| cadmpeg_ir::document::Topology {
        faces: ids.iter().map(|id| face(id)).collect(),
        ..Default::default()
    };
    let red = Color::new(1.0, 0.0, 0.0, 1.0).expect("red");
    let blue = Color::new(0.0, 0.0, 1.0, 1.0).expect("blue");
    let mut geometry = topology(&["inventor:brep:entity#30"]);
    let mut states = std::collections::BTreeMap::from([(
        4,
        crate::feature::history_bodies::StateRecords {
            geometry: topology(&["inventor:brep:entity#30", "inventor:brep:entity#31"]),
            ..Default::default()
        },
    )]);
    states.get_mut(&4).expect("state").geometry.faces[1].color = Some(blue);
    let colours = std::collections::HashMap::from([
        (face("inventor:brep:entity#30").id, red),
        (face("inventor:brep:entity#31").id, red),
    ]);
    super::colour_faces(&mut geometry, &mut states, &colours);
    let colours_of = |topology: &cadmpeg_ir::document::Topology| {
        topology
            .faces
            .iter()
            .map(|face| face.color)
            .collect::<Vec<_>>()
    };
    assert_eq!(colours_of(&geometry), [Some(red)]);
    assert_eq!(colours_of(&states[&4].geometry), [Some(red), Some(blue)]);
}

fn codes(
    stats: &cadmpeg_asm::brep::stats::Stats,
) -> Vec<(cadmpeg_ir::report::loss::LossKind, String)> {
    cadmpeg_asm::brep::AsmBrep {
        stats: stats.clone(),
        ..Default::default()
    }
    .losses()
    .iter()
    .filter_map(super::kernel_loss)
    .map(|loss| (loss.code, loss.message))
    .collect()
}

#[test]
fn kernel_stats_report_assumed_helix_axes_and_undecoded_procedural_surfaces() {
    let mut stats = cadmpeg_asm::brep::stats::Stats::default();
    assert!(codes(&stats).is_empty());
    stats.helix_axes_assumed = 3;
    let losses = codes(&stats);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].0,
        InventorLossCode::GeometryHelixAxisAssumed.kind()
    );
    assert!(losses[0].1.starts_with("3 helix curve record(s) "));
    stats.unknown_surface_kinds.insert("spline".into(), 2);
    let losses = codes(&stats);
    assert_eq!(losses.len(), 2);
    assert_eq!(
        losses[0].0,
        InventorLossCode::GeometryProceduralSurfaceNotTransferred.kind()
    );
    assert!(losses[0].1.starts_with("2 face(s) "));
}

#[test]
fn kernel_stats_report_unread_tolerant_coedge_extensions() {
    let mut stats = cadmpeg_asm::brep::stats::Stats::default();
    assert!(codes(&stats).is_empty());
    stats
        .other_record_kinds
        .insert("tcoedge-extension-unsettled".into(), 2);
    stats
        .other_record_kinds
        .insert("tcoedge-extension-tail-unread".into(), 3);
    let losses = codes(&stats);
    assert_eq!(losses.len(), 2);
    assert_eq!(
        losses[0].0,
        InventorLossCode::GeometryTolerantCoedgeExtensionUnsettled.kind()
    );
    assert!(losses[0]
        .1
        .starts_with("2 tolerant coedge record(s) of save format 213 or 215 "));
    assert_eq!(
        losses[1].0,
        InventorLossCode::GeometryTolerantCoedgeExtensionTailUnread.kind()
    );
    assert!(losses[1]
        .1
        .starts_with("3 tolerant coedge record(s) keep their parameter interval"));
}

#[test]
fn kernel_stats_report_reduced_surfaces_and_unread_records() {
    let mut stats = cadmpeg_asm::brep::stats::Stats {
        partial_procedural_supports: 2,
        ..Default::default()
    };
    for (kind, count) in [
        ("cached-procedural-surface-untyped", 3),
        ("procedural-surface-fields-unprojected", 4),
        ("mesh_data", 5),
    ] {
        stats.other_record_kinds.insert(kind.into(), count);
    }
    let losses = codes(&stats);
    let starts = [
        (
            InventorLossCode::GeometryProceduralSurfaceUntyped,
            "3 surface construction(s) ",
        ),
        (
            InventorLossCode::GeometryProceduralSurfaceFieldsUnprojected,
            "4 blend construction(s) ",
        ),
        (
            InventorLossCode::GeometryBlendSupportPartial,
            "2 rolling-ball blend definition(s) ",
        ),
        (InventorLossCode::KernelRecordsUnread, "5 record(s) "),
    ];
    assert_eq!(losses.len(), starts.len());
    for ((code, message), (expected, start)) in losses.iter().zip(starts) {
        assert_eq!(*code, expected.kind());
        assert!(message.starts_with(start), "{message}");
    }
}

#[test]
fn kernel_stats_report_curves_that_the_document_lacks() {
    let mut stats = cadmpeg_asm::brep::stats::Stats::default();
    stats.procedural_curve_kinds.insert("intcurve".into(), 2);
    stats.undecoded_pcurve_kinds.insert("pcurve".into(), 4);
    stats
        .other_record_kinds
        .insert("tcoedge-use-curve-invalid-interval".into(), 5);
    let losses = codes(&stats);
    let starts = [
        (
            InventorLossCode::GeometryProceduralCurveUndecoded,
            "2 edge(s) ",
        ),
        (InventorLossCode::GeometryPcurveUndecoded, "4 coedge(s) "),
        (
            InventorLossCode::GeometryUseCurveIntervalInvalid,
            "5 tolerant-coedge use curve(s) ",
        ),
    ];
    assert_eq!(losses.len(), starts.len());
    for ((code, message), (expected, start)) in losses.iter().zip(starts) {
        assert_eq!(*code, expected.kind());
        assert!(message.starts_with(start), "{message}");
    }
}

#[test]
fn an_edge_with_a_fitted_curve_is_charged() {
    let brep = cadmpeg_asm::brep::AsmBrep {
        approximated_procedural_curve_edges: vec![
            cadmpeg_asm::brep::ApproximatedProceduralCurveEdge {
                edge: cadmpeg_ir::ids::EdgeId::try_from("inventor:brep:edge#7").unwrap(),
                record_index: 7,
                max_residual: 2.5e-4,
            },
        ],
        ..Default::default()
    };
    let losses = brep
        .losses()
        .iter()
        .filter_map(super::kernel_loss)
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        loss.code,
        InventorLossCode::GeometryProceduralCurveApproximated.kind()
    );
    assert!(loss
        .message
        .starts_with("1 cacheless procedural intcurve edge(s) "));
}

#[test]
fn each_history_state_with_assumed_helix_axes_is_charged() {
    let state = |helix_axes_assumed| crate::feature::history_bodies::StateRecords {
        helix_axes_assumed,
        ..Default::default()
    };
    let states = std::collections::BTreeMap::from([(2, state(0)), (5, state(3))]);
    let losses = super::state_helix_losses(&states).collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, InventorLossCode::GeometryHelixAxisAssumed.kind());
    assert!(
        loss.message
            .starts_with("history state 5: 3 helix curve record(s) "),
        "{}",
        loss.message
    );
}

/// The messages of the selector losses that a decode of the primary fixture
/// charges when its B-rep record stores `selector`.
fn selector_loss_messages(brep_selector: Option<u32>) -> Vec<String> {
    let source = primary_envelope_fixture_with(EnvelopeDeclarations {
        brep_selector,
        ..EnvelopeDeclarations::default()
    });
    InventorCodec
        .decode(&mut std::io::Cursor::new(source), &DecodeOptions::default())
        .expect("primary fixture decodes")
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == InventorLossCode::RseRecordSelectorAssumed.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_paged_selector_charges_no_selector_loss() {
    assert!(selector_loss_messages(None).is_empty());
    assert!(selector_loss_messages(Some(0x100)).is_empty());
}

#[test]
fn a_page_zero_selector_reads_its_low_byte_with_a_loss() {
    assert_eq!(
        selector_loss_messages(Some(0)),
        ["Read the type of 1 RSe record(s) from the selector low byte: the selector has page 0 or nonzero bits 16 to 31."]
    );
}

#[test]
fn a_selector_with_high_bits_reads_its_low_byte_with_a_loss() {
    assert_eq!(
        selector_loss_messages(Some(0x0001_0100)),
        ["Read the type of 1 RSe record(s) from the selector low byte: the selector has page 0 or nonzero bits 16 to 31."]
    );
}

#[test]
fn a_paged_index_past_the_type_table_reads_its_low_byte_with_a_loss() {
    assert_eq!(
        selector_loss_messages(Some(0x200)),
        ["Read the type of 1 RSe record(s) from the selector low byte: the paged index is past the type table."]
    );
}
