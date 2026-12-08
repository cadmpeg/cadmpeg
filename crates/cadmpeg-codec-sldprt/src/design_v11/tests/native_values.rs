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
fn a_base_body_is_named() {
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
        FeatureOperation::Native { .. }
    ));
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureNativeKindRetained,
    );
    let message = &note.unwrap().message;
    assert!(message.contains(base.id.as_str()), "{message}");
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
