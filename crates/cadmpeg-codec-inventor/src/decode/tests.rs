// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::{wire, EditableDecodeResult};

use cadmpeg_core::decode::{
    ArenaClass, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, View,
};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::ids::IdentityKey;

mod native_admission;
mod pmdc_versions;
mod presentation_admission;
mod property_admission;

use super::{
    collect_companion_referenced_models, known_property_set_fmtid, preview_bytes,
    MetadataProjection,
};
use crate::container::ReferenceModel;
use crate::loss::InventorLossCode;
use crate::native::{DatabaseIssueRecord, DatabaseRecord, DatabaseReferenceRecord};
use crate::property_set::{Property, PropertyValue};
use crate::test_support::quoted_names;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, fixture, primary_envelope_fixture,
    primary_envelope_fixture_with_design, primary_envelope_fixture_with_drawing,
    primary_envelope_fixture_with_kernel, EnvelopeDeclarations,
};
use crate::InventorCodec;
use cadmpeg_container::property_set::value::{StoredText, Value, CODE_PAGE_UTF16};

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
fn a_summary_field_with_two_values_keeps_the_first_and_names_the_property() {
    let tracking = known_property_set_fmtid("Design Tracking Properties").expect("tracking fmtid");
    let mut projection = MetadataProjection::default();
    for value in ["P-1", "P-2", "P-3"] {
        consider(&mut projection, &tracking, 5, Some("Part Number"), value);
    }
    assert_eq!(projection.part_number.as_deref(), Some("P-1"));
    assert_eq!(
        projection.conflicts,
        std::collections::BTreeSet::from(["part_number"])
    );
    assert_eq!(projection.unmapped, 0);

    let mut unit_code = None;
    let mut conflicted = false;
    let mut conflict_events = 0;
    for code in [11269_i64, 11272, 11268] {
        let changed = super::observe_first(&mut unit_code, conflicted, code, |value| value);
        conflicted |= changed;
        conflict_events += usize::from(changed);
    }
    assert_eq!(unit_code, Some(11269));
    assert_eq!(conflict_events, 1);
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
fn inventor_clipboard_preview_requires_matching_png_dimensions() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "u32:3 u16:8 u16:4 u16:5 u16:0");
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
        cadmpeg_ir::brep::Topology::default(),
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
fn an_unverified_acis_carrier_recovers_the_same_solid_as_a_verified_one() {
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
    let start = cadmpeg_asm::acis_header::parse(&sphere)
        .unwrap()
        .record_stream_start(&sphere)
        .unwrap();
    let given_up = marks(&sphere[..start + 4]);
    assert_eq!(given_up.len(), 1);
    assert!(given_up[0].0.starts_with("inventor:source:part#"));
    assert_eq!(given_up[0].1, [cadmpeg_core::decode::ArenaClass::Model]);
}

fn codes(
    stats: &cadmpeg_asm::brep::stats::Stats,
) -> Vec<(cadmpeg_ir::report::loss::LossKind, String)> {
    let brep = cadmpeg_asm::brep::AsmBrep {
        stats: stats.clone(),
        ..Default::default()
    };
    cadmpeg_asm::brep::loss::settle_losses(brep.losses(), &[], super::kernel_loss)
        .into_iter()
        .map(|loss| (loss.code, loss.message))
        .collect()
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
        ("procedural-surface-support-pcurve-dropped", 6),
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
            InventorLossCode::GeometrySupportChartUnresolved,
            "6 surface construction(s) ",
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
fn each_kind_of_retained_kernel_record_has_its_own_loss() {
    use cadmpeg_asm::brep::loss::RetainedKind;
    let mut brep = cadmpeg_asm::brep::AsmBrep::default();
    let cases = [
        (
            "inventor:brep:tvertex#1",
            RetainedKind::Vertex,
            InventorLossCode::GeometryVertexToleranceUnresolved,
        ),
        (
            "inventor:brep:tedge#2",
            RetainedKind::Edge,
            InventorLossCode::GeometryEdgeToleranceUnresolved,
        ),
        (
            "inventor:brep:shell#3",
            RetainedKind::Shell,
            InventorLossCode::TopologyShellUnprojected,
        ),
        (
            "inventor:brep:untyped-record#4",
            RetainedKind::Unnamed,
            InventorLossCode::KernelRecordNameUnresolved,
        ),
    ];
    for (id, kind, _) in &cases {
        let id = cadmpeg_ir::ids::UnknownId::try_from(*id).unwrap();
        brep.retained_kinds.insert(id.clone(), *kind);
        brep.unknowns
            .push(cadmpeg_ir::native::unknown::UnknownRecord::retained(
                id,
                0,
                Vec::new(),
                Vec::new(),
            ));
    }
    let losses = cadmpeg_asm::brep::loss::settle_losses(brep.losses(), &[], super::kernel_loss);
    assert!(losses
        .iter()
        .map(|loss| &loss.code)
        .eq(cases.map(|(_, _, code)| code.kind()).iter()));
}

#[test]
fn unmapped_support_chart_charges_support_chart_loss() {
    let ir = cadmpeg_test_support::intersection::unbound_support(false, true);
    let losses = cadmpeg_asm::brep::loss::settle_losses(
        std::iter::empty(),
        &ir.geometry.procedural_curves,
        super::kernel_loss,
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::GeometrySupportChartUnresolved.kind()
    );
    assert!(losses[0]
        .message
        .starts_with("Curve test:model:construction#0 support side 0 "));
}

#[test]
fn a_doubtful_reference_name_is_assumed_only_if_no_other_source_states_it() {
    let doubtful = |name: &str, others: &[&str]| ReferenceModel {
        name: name.to_owned(),
        doubt: Some(others.iter().map(|other| (*other).to_owned()).collect()),
    };
    let references = [
        doubtful("use.ipt", &[]),
        doubtful("1plate.ipt", &["late.ipt", "plate.ipt"]),
        doubtful("frame.iam", &[]),
        doubtful("FRAME.iam", &["RAME.iam"]),
        doubtful("part.ipt", &[]),
        ReferenceModel {
            name: "Part.ipt".to_owned(),
            doubt: None,
        },
    ];
    let collect = |database: &[DatabaseReferenceRecord]| {
        let (models, assumed) =
            collect_companion_referenced_models(&references, &[], database, &[]);
        let readings: Vec<Vec<String>> = assumed.iter().map(|names| quoted_names(names)).collect();
        (models, readings)
    };
    let (models, readings) = collect(&[]);
    assert_eq!(models, ["use.ipt", "1plate.ipt", "frame.iam", "part.ipt"]);
    assert_eq!(
        readings,
        [
            vec!["use.ipt"],
            vec!["1plate.ipt", "late.ipt", "plate.ipt"],
            vec!["frame.iam"],
            vec!["FRAME.iam", "RAME.iam"],
        ]
    );
    let frame = DatabaseReferenceRecord {
        id: String::new(),
        band: 0,
        ordinal: 0,
        index: 1,
        database_id: String::new(),
        path: "FRAME.iam".to_owned(),
        band_label: String::new(),
        name: String::new(),
        values: [0; 3],
    };
    let (models, readings) = collect(&[frame]);
    assert_eq!(models, ["FRAME.iam", "use.ipt", "1plate.ipt", "part.ipt"]);
    assert_eq!(
        readings,
        [vec!["use.ipt"], vec!["1plate.ipt", "late.ipt", "plate.ipt"],]
    );
}
