// SPDX-License-Identifier: Apache-2.0
//! Features that keep their native kind.

use super::*;

/// The loss names each record that keeps a kind with values, children or text
/// of its own.
#[test]
fn a_native_kind_with_values_of_its_own_is_named() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part">
            <Feature Name="Odd" Type="CustomOperation" id="11" Mode="custom"/>
            <Feature Name="Bare" Type="Localized" id="12"/>
            <Cell Name="Text" id="13">TOLERANCES</Cell>
        </Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let id = |name| feature_named(result.ir(), name).id.as_str();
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
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Imported1" id="11"/></Keywords>"#,
        &[("moBaseBody_c", "Imported1", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let base = feature_named(result.ir(), "Imported1");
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
fn an_imported_kind_without_an_archive_class_is_named() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords><Feature Name="Base" Type="Imported" id="11"/></Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = feature_named(result.ir(), "Base");
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Native { .. }
    ));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureNativeKindRetained,
    )
    .unwrap();
    assert!(note.message.contains(feature.id.as_str()));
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
        let node = feature_named(result.ir(), "Node");
        assert!(matches!(
            node.definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(noted(&result.report().losses, code).is_some(), "{kind}");
    }
}

#[test]
fn a_net_blend_is_a_loft_and_names_unresolved_inputs() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Boundary" id="11"/></Keywords>"#,
        &[("moNetBlend_c", "Boundary", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = feature_named(result.ir(), "Boundary");
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Loft(_)
    ));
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

#[test]
fn a_classless_node_names_its_unresolved_role() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Node" Type="CustomNode" id="19"/></Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = feature_named(result.ir(), "Node");
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Native { .. }
    ));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureClasslessRoleUnresolved,
    )
    .unwrap();
    assert!(note.message.contains(feature.id.as_str()));
    assert!(note.message.contains("native history type \"CustomNode\""));
    assert!(note
        .message
        .contains("no bound input class, decoded operands"));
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
    let FeatureOperation::Loft(loft) = &feature_named(&ir, "Boundary").definition.operation else {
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

#[test]
fn a_split_body_keeps_its_class_and_names_unread_operands() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Stock" Type="Localized" id="11"/></Keywords>"#,
        &[("moSplitBody_c", "Stock", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = feature_named(result.ir(), "Stock");
    let FeatureOperation::Native { kind, .. } = &feature.definition.operation else {
        panic!("native split body")
    };
    assert_eq!(kind.as_str(), "sldprt:moSplitBody_c");
    assert!(noted(
        &result.report().losses,
        SldprtLossCode::SplitBodyOperandsUnread
    )
    .is_some());
    assert!(noted(&result.report().losses, SldprtLossCode::SplitBodyHeadUnread).is_some());
    assert!(noted(
        &result.report().losses,
        SldprtLossCode::SplitBodyHeadInferred
    )
    .is_none());
}

#[test]
fn a_block_instance_loss_names_its_missing_operands() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Instance1" id="11"/></Keywords>"#,
        &[("moSketchBlockInst_c", "Instance1", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let instance = feature_named(result.ir(), "Instance1");
    let note = noted(
        &result.report().losses,
        SldprtLossCode::DesignNativeValueOmitted,
    )
    .unwrap();
    assert!(note.message.contains(instance.id.as_str()));
    assert!(note.message.contains("block definition reference"));
    assert!(note.message.contains("instance placement"));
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
        let later = feature_named(result.ir(), "Later");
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
fn empty_tree_folders_are_no_design_features() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Lights and Cameras" Type="Lights and Cameras" id="2"/><Feature Name="Views" Type="Exploded Views" id="158"/><Feature Name="Later" Type="CustomNode" id="192"/></Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let names = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
        .collect::<Vec<_>>();
    assert!(names.contains(&"Later"));
    assert!(!names.contains(&"Lights and Cameras"));
    assert!(!names.contains(&"Views"));
}

#[test]
fn a_saved_body_is_a_linked_stored_feature() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part"><Feature Name="Stock1" id="11"/></Keywords>"#,
        &[("moSavedExtBody_c", "Stock1", 11)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let saved = feature_named(result.ir(), "Stock1");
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

/// A record that only the `Config-0` stream declares takes its class from there.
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
        feature_named(ir, "Turn").definition.operation,
        FeatureOperation::Revolve(_)
    ));
}
