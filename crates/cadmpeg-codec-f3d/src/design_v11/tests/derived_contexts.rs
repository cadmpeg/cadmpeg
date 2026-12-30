// SPDX-License-Identifier: Apache-2.0
//! The timeline item of a derive record in the design of a whole document.

use super::*;
use crate::design::decode::derived_context::CONTEXT_TYPE;
use crate::loss::F3dLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::derived_context::DesignDerivedContext;
use cadmpeg_ir::design::feature::StoredOrigin;

const VERSION: &str = "urn:adsk.wipprod:fs.file:vf.SourceKey?version=17";

#[test]
fn the_item_of_a_derive_without_a_scope_links_its_source_and_stays_incomplete() {
    let context: DesignDerivedContext = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-derived-context#900"), "byte_offset": 900,
        "record_index": 40, "ordinal": 1, "source_name": "Source v17",
        "source_version_urn": VERSION, "scopes": [], "empty_body_container": true
    }))
    .unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    // The archive reader links this definition after its derives add theirs.
    let external = cadmpeg_ir::ExternalDocument {
        version: cadmpeg_core::text::NonBlankString::new(VERSION),
        ..Default::default()
    };
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product-definition#external")
                .unwrap(),
            cadmpeg_ir::products::Storage::External(external),
        ));
    let mut losses = Vec::new();
    let mut marks = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        native
            .set_arena(ctx, "design_derived_contexts", &[context])
            .unwrap();
        native
            .set_arena(
                ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &[40])],
            )
            .unwrap();
        native
            .set_arena(ctx, "design_types", &[record_type(CONTEXT_TYPE, vec![40])])
            .unwrap();
        marks = crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap()
        .marks;
    });
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature: {:#?}", ir.design.features);
    };
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        origin: StoredOrigin::Linked(link),
        ..
    } = &feature.definition.operation
    else {
        panic!("a link: {feature:#?}");
    };
    assert!(bodies.is_empty(), "{bodies:?}");
    let source = &link.document.as_ref().expect("a document").definition;
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == *source)
        .expect("the definition of the source document");
    assert_eq!(definition.label.as_deref(), Some("Source v17"));
    let [mark] = marks.as_slice() else {
        panic!("one mark: {marks:#?}");
    };
    assert_eq!(
        mark.owner,
        super::super::exactness::MarkOwner::Feature(feature.id.clone())
    );
    for code in [
        F3dLossCode::FeatureDerivedSourceAssumed,
        F3dLossCode::FeatureDesignOperandOmitted,
    ] {
        let prefix = format!("feature {}: ", feature.id);
        assert!(losses
            .iter()
            .any(|loss| loss.code == code.kind() && loss.message.starts_with(&prefix)));
    }
    let incomplete = losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureDefinitionIncomplete.kind())
        .expect("the item is incomplete");
    let record = feature.native_ref.as_ref().expect("the record of the item");
    assert!(
        incomplete.message.contains(record.as_str()),
        "{}",
        incomplete.message
    );
    ir.finalize();
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}
