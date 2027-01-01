// SPDX-License-Identifier: Apache-2.0
//! Features that keep their native kind.

use super::*;
use crate::test_support::design;
use crate::test_support::history::with_history;
use cadmpeg_ir::design::options::BodyForm;

#[test]
fn a_native_kind_with_values_of_its_own_is_named() {
    let result = decoded_history(
        br#"<Keywords Name="Part">
            <Feature Name="Odd" Type="CustomOperation" id="11" Mode="custom"/>
            <Feature Name="Bare" Type="Localized" id="12"/>
            <Cell Name="Text" id="13">TOLERANCES</Cell>
        </Keywords>"#,
        &[],
    );
    let id = |name| design::feature(result.ir(), name).id.as_str();
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureNativeKindRetained,
    );
    let message = &note.unwrap().message;
    assert!(message.contains(id("Odd")), "{message}");
    assert!(!message.contains(id("Bare")), "{message}");
    assert!(message.contains(id("Text")), "{message}");
}

#[test]
fn a_base_body_is_an_imported_stored_feature() {
    let result = decoded_history(
        br#"<Keywords Name="Part"><Feature Name="Imported1" id="11"/></Keywords>"#,
        &[("moBaseBody_c", "Imported1", 11)],
    );
    let base = design::feature(result.ir(), "Imported1");
    assert!(matches!(
        base.definition.operation,
        FeatureOperation::Stored {
            bodies: None,
            origin: cadmpeg_ir::design::feature::StoredOrigin::Imported {},
            ..
        }
    ));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureImportedOptionsUnread,
    );
    let message = &note.unwrap().message;
    assert!(message.contains(base.id.as_str()), "{message}");
    assert!(noted(
        &result.report().losses,
        SldprtLossCode::FeatureNativeKindRetained
    )
    .is_none_or(|note| !note.message.contains(base.id.as_str())));
}

#[test]
fn incomplete_native_forms_have_distinct_losses() {
    for (kind, code) in [
        ("Attribute", SldprtLossCode::FeatureAttributeNativeRetained),
        (
            "Sketch Picture",
            SldprtLossCode::FeatureSketchPictureNativeRetained,
        ),
        (
            "Annotations",
            SldprtLossCode::FeatureAnnotationsNativeRetained,
        ),
        ("Weldment", SldprtLossCode::FeatureWeldmentNativeRetained),
        (
            "Coincident",
            SldprtLossCode::FeatureCoincidentNativeRetained,
        ),
        (
            "Surface-Imported",
            SldprtLossCode::FeatureImportedSurfaceNativeRetained,
        ),
    ] {
        let xml =
            format!("<Keywords><Feature Name=\"Node\" Type=\"{kind}\" id=\"37\"/></Keywords>");
        let source = with_history(sldprt_with_body(&triangle_body()), xml.as_bytes(), &[]);
        let result = SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&source)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let node = design::feature(result.ir(), "Node");
        assert!(matches!(
            node.definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(noted(&result.report().losses, code).is_some(), "{kind}");
    }
}

#[test]
fn a_net_blend_is_a_loft_and_names_unresolved_inputs() {
    let result = decoded_history(
        br#"<Keywords Name="Part"><Feature Name="Boundary" id="11"/></Keywords>"#,
        &[("moNetBlend_c", "Boundary", 11)],
    );
    let feature = design::feature(result.ir(), "Boundary");
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("a loft");
    };
    assert_eq!(loft.output.body, Some(BodyForm::Sheet));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureNetBlendInputsUnresolved,
    )
    .unwrap();
    assert!(note.message.contains(feature.id.as_str()));
    assert!(note.message.contains("are dropped"), "{}", note.message);
    assert!(note.message.contains("as a loft"), "{}", note.message);
    assert!(note.message.contains("EV-58"), "{}", note.message);
}

/// `docs/formats/sldprt.md`: a solid boundary is a `Boundary` element of the history.
#[test]
fn a_net_blend_of_a_boundary_element_makes_a_solid() {
    let result = decoded_history(
        br#"<Keywords Name="Part"><Boundary Name="Boundary" id="11"/></Keywords>"#,
        &[("moNetBlend_c", "Boundary", 11)],
    );
    let feature = design::feature(result.ir(), "Boundary");
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("a loft");
    };
    assert_eq!(loft.output.body, Some(BodyForm::Solid));
}

#[test]
fn net_blend_cells_reach_the_loft_native_options() {
    use crate::layout::feature_object_block_tail as tail;
    use cadmpeg_ir::design::options::NativeOption;

    let mut payload = resolved_feature_classes_with_ids(&[("moNetBlend_c", "Boundary", 11)]);
    payload.extend([0xff, 0xfe, 0xff, 0]);
    let mut trailer = vec![0; tail::LEN];
    trailer[..5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
    trailer[tail::TWO..tail::TWO + 2].copy_from_slice(&2u16.to_le_bytes());
    payload.extend(trailer);
    payload.extend(0u16.to_le_bytes());
    for reference in [17u16, 29] {
        payload.extend(1u32.to_le_bytes());
        payload.extend(1u16.to_le_bytes());
        payload.extend(reference.to_le_bytes());
    }
    payload.extend(0u16.to_le_bytes());
    for value in [1u32, 42, 3, 1] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(1u16.to_le_bytes());
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Feature Name="Boundary" id="11"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &payload,
    ));
    let ir = decode(&source);
    let FeatureOperation::Loft(loft) = &design::feature(&ir, "Boundary").definition.operation
    else {
        panic!("net blend loft");
    };
    let native_options = &loft.native_options;
    assert!(
        matches!(&native_options["sldprt:NetBlendReferenceCell1"], NativeOption::Text(Dimension::Literal(value)) if value.as_str() == "1:17")
    );
    assert!(
        matches!(&native_options["sldprt:NetBlendReferenceCell2"], NativeOption::Text(Dimension::Literal(value)) if value.as_str() == "1:29")
    );
    assert!(
        matches!(&native_options["sldprt:NetBlendControl3"], NativeOption::Text(Dimension::Literal(value)) if value.as_str() == "42")
    );
}

fn net_blend_payload(tail_len: usize) -> Vec<u8> {
    use crate::layout::feature_object_block_tail as tail;

    let mut payload = resolved_feature_classes_with_ids(&[("moNetBlend_c", "Boundary", 11)]);
    payload.extend([0xff, 0xfe, 0xff, 0]);
    let mut trailer = vec![0; tail_len];
    trailer[..5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
    trailer[tail::TWO..tail::TWO + 2].copy_from_slice(&2u16.to_le_bytes());
    payload.extend(trailer);
    payload.extend(0u16.to_le_bytes());
    for reference in [17u16, 29] {
        payload.extend(1u32.to_le_bytes());
        payload.extend(1u16.to_le_bytes());
        payload.extend(reference.to_le_bytes());
    }
    payload.extend(0u16.to_le_bytes());
    for value in [1u32, 42, 3, 1] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(1u16.to_le_bytes());
    payload
}

fn decode_net_blend_losses(tail_len: usize, extra_blocks: &[(&str, &[u8])]) -> Vec<String> {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Feature Name="Boundary" id="11"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &net_blend_payload(tail_len),
    ));
    for (name, bytes) in extra_blocks {
        source.extend(make_block(0x43, name, bytes));
    }
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .expect("decode net blend part");
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::FeatureArchiveLayoutAssumed.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn net_blend_uses_storage_version_when_sw_version_is_absent() {
    let extended_tail = crate::layout::feature_object_block_tail::LEN + 4;
    let assumed =
        decode_net_blend_losses(extended_tail, &[("_MO_VERSION_14000/Biography", &[0; 4])]);
    assert!(
        assumed.is_empty(),
        "storage version 14000 should prefer the extended tail without assumption losses: {assumed:?}"
    );
}

#[test]
fn net_blend_uses_the_configuration_stream_version_before_the_storage_version() {
    let extended_tail = crate::layout::feature_object_block_tail::LEN + 4;
    let mut config = [0; 26];
    config[22..].copy_from_slice(&14_000_u32.to_le_bytes());
    let assumed = decode_net_blend_losses(
        extended_tail,
        &[
            ("Contents/Config-0", &config),
            ("_MO_VERSION_9000/Biography", &[0; 4]),
        ],
    );
    assert!(assumed.is_empty(), "{assumed:?}");
}

#[test]
fn net_blend_uses_whitespace_padded_and_rejects_zero_sw_version() {
    let default_tail = crate::layout::feature_object_block_tail::LEN;
    let extended_tail = default_tail + 4;
    let padded = decode_net_blend_losses(
        extended_tail,
        &[(
            "Contents/SolidWorks",
            br#"<?xml version="1.0"?><swSolidWorks swVersion=" 15000 "/>"#,
        )],
    );
    assert!(
        padded.is_empty(),
        "whitespace-padded swVersion 15000 should prefer the extended tail: {padded:?}"
    );
    let zero = decode_net_blend_losses(
        default_tail,
        &[(
            "Contents/SolidWorks",
            br#"<?xml version="1.0"?><swSolidWorks swVersion="0"/>"#,
        )],
    );
    assert!(
        zero.is_empty(),
        "swVersion=\"0\" must not trigger the pre-10000 short tail: {zero:?}"
    );
}

#[test]
fn light_type_tokens_leave_later_history_reachable() {
    for kind in [
        "Ambient",
        "Umgebung",
        "Gerichtet",
        "Directional1",
        "Gerichtet2",
        "Point3",
        "Punkt4",
        "Spot5",
    ] {
        let xml = format!(
            "<Keywords Name=\"Part\"><Feature Name=\"Light\" Type=\"{kind}\" id=\"91\"/><Feature Name=\"Later\" Type=\"CustomNode\" id=\"92\"/></Keywords>"
        );
        let source = with_history(sldprt_with_body(&triangle_body()), xml.as_bytes(), &[]);
        let result = SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&source)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(!result
            .ir()
            .design
            .features
            .iter()
            .any(|f| f.name.as_deref() == Some("Light")));
        let later = design::feature(result.ir(), "Later");
        assert!(matches!(
            later.definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(noted(
            &result.report().losses,
            SldprtLossCode::FeatureSceneRoleAssumed
        )
        .is_some());
    }
}

#[test]
fn a_loss_names_the_feature_of_its_history_record_and_else_the_record() {
    let result = decoded_history(
        br#"<Keywords Name="Part">
            <Feature Name="Light" Type="Spot5" id="91"/>
            <Feature Name="Skin" Type="Localized" id="92"/>
        </Keywords>"#,
        &[("moRefSurface_c", "Skin", 92)],
    );
    let losses = &result.report().losses;
    let entity = |code| noted(losses, code).unwrap().entity.as_deref();
    let skin = design::feature(result.ir(), "Skin");
    assert_eq!(
        entity(SldprtLossCode::FeatureImportedSurfaceAssumed),
        Some(skin.id.as_str())
    );
    let native = crate::test_support::native::sldprt_native(result.ir());
    let mut records = native.feature_histories.iter().flat_map(|h| &h.features);
    let light = records.find(|record| record.name == "Light").unwrap();
    assert_eq!(
        entity(SldprtLossCode::FeatureSceneRoleAssumed),
        Some(light.id.as_str())
    );
}

#[test]
fn a_saved_body_is_a_linked_stored_feature() {
    let result = decoded_history(
        br#"<Keywords Name="Part"><Feature Name="Stock1" id="11"/></Keywords>"#,
        &[("moSavedExtBody_c", "Stock1", 11)],
    );
    let saved = design::feature(result.ir(), "Stock1");
    assert!(matches!(
        saved.definition.operation,
        FeatureOperation::Stored {
            bodies: None,
            origin: cadmpeg_ir::design::feature::StoredOrigin::Linked(_),
            ..
        }
    ));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureSavedBodyLinkUnread,
    );
    assert!(note.unwrap().message.contains(saved.id.as_str()));
}

#[test]
fn a_record_declared_in_the_configuration_stream_takes_its_class() {
    let keywords = br#"<Keywords Name="Part"><Feature Name="Lamps" Type="Localized" id="19"/><Feature Name="Turn" Type="Localized2" id="33"/></Keywords>"#;
    let mut source = with_history(sldprt_with_body(&triangle_body()), keywords, &[]);
    source.extend(crate::test_support::container::make_block(
        0x42,
        "Contents/Config-0",
        &crate::test_support::history::resolved_feature_classes_with_ids(&[
            ("moEnvFolder_c", "Lamps", 19),
            ("moRevolution_c", "Turn", 33),
        ]),
    ));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    assert!(!ir
        .design
        .features
        .iter()
        .any(|feature| feature.name.as_deref() == Some("Lamps")));
    assert!(matches!(
        design::feature(ir, "Turn").definition.operation,
        FeatureOperation::Revolve(_)
    ));
}
