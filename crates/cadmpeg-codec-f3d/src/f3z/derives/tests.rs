// SPDX-License-Identifier: Apache-2.0

use super::{apply, link_features, link_timeline_item, source_selection, Followed};
use crate::design::decode::external_derive::DesignExternalDerive;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_test_support::design::bare_feature;

const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#10";
const OTHER: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#20";

fn feature(index: usize, operation: FeatureOperation, native_ref: Option<&str>) -> Feature {
    Feature {
        native_ref: native_ref.map(|value| Identity::try_from(value).unwrap()),
        ..bare_feature(
            FeatureId::mint(format!("f3d:model:feature#{index}")).unwrap(),
            operation,
        )
    }
}

fn stored(origin: StoredOrigin) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: Some(Vec::new()),
        tessellations: Vec::new(),
        origin,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

fn definition() -> ProductDefinitionId {
    ProductDefinitionId::mint("f3d:model:product-definition#source").unwrap()
}

#[test]
fn derive_scope_links_only_its_base_stored_feature() {
    let scope = SCOPE.to_owned();
    let mut features = vec![
        feature(0, stored(StoredOrigin::Base {}), Some(SCOPE)),
        feature(1, stored(StoredOrigin::Base {}), Some(OTHER)),
        feature(2, stored(StoredOrigin::Snapshot {}), Some(SCOPE)),
        feature(
            3,
            FeatureOperation::unresolved(OperationFamily::Pattern),
            Some(SCOPE),
        ),
        feature(4, stored(StoredOrigin::Base {}), None),
    ];
    let linked = link_features(&mut features, &[&scope], &definition(), None);
    assert_eq!(linked, vec![SCOPE.to_owned()]);
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &features[0].definition.operation
    else {
        panic!("the base feature of the scope is linked");
    };
    assert_eq!(link.document.as_ref().unwrap().definition, definition());
    assert_eq!(link.associative, Some(true));
    assert_eq!(link.native_ref.as_ref().map(Identity::as_str), Some(SCOPE));
    assert!(link.source.is_none() && link.transform.is_none() && link.state.is_none());
    for index in [1, 4] {
        assert!(matches!(
            &features[index].definition.operation,
            FeatureOperation::Stored {
                origin: StoredOrigin::Base {},
                ..
            }
        ));
    }
    assert!(matches!(
        &features[2].definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Snapshot {},
            ..
        }
    ));
    assert!(matches!(
        &features[3].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
}

#[test]
fn derive_scope_without_a_scope_row_links_nothing() {
    let mut features = vec![feature(0, stored(StoredOrigin::Base {}), Some(SCOPE))];
    assert!(link_features(&mut features, &[], &definition(), None).is_empty());
}

#[test]
fn derive_link_states_the_selected_source_elements_instead_of_the_document() {
    let targets = [276, 275];
    let selection = source_selection(&targets, &[], &definition()).unwrap();
    assert_eq!(selection.at, Anchor::Current);
    let Picks::Named(picks) = &selection.picks else {
        panic!("the derive names its source elements");
    };
    assert_eq!(picks.as_slice().len(), 2);
    for pick in picks.as_slice() {
        assert_eq!(pick.target, PickTarget::Native { within: None });
        let Some(PickContext::Definition(context)) = &pick.context else {
            panic!("a derive pick resolves in the source definition");
        };
        assert_eq!(context.definition, definition());
    }
    assert!(source_selection(&[], &[], &definition()).is_none());
    let repeated = source_selection(&[275, 275], &[], &definition()).unwrap();
    let Picks::Named(repeated) = &repeated.picks else {
        panic!("the derive names its source elements");
    };
    assert_eq!(repeated.as_slice().len(), 1);

    let scope = SCOPE.to_owned();
    let mut features = vec![feature(0, stored(StoredOrigin::Base {}), Some(SCOPE))];
    link_features(&mut features, &[&scope], &definition(), Some(&selection));
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &features[0].definition.operation
    else {
        panic!("the base feature of the scope is linked");
    };
    assert_eq!(link.source.as_ref(), Some(&selection));
    assert!(link.document.is_none());
}

#[derive(serde::Serialize)]
struct ScopeRecord {
    id: String,
    record_index: u64,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<Label>,
}

#[derive(serde::Serialize)]
struct Label {
    value: &'static str,
    offset: u64,
}

/// A document with the derived base scopes [`SCOPE`] and [`OTHER`], each with
/// one stored feature, where the tail of [`SCOPE`] stores `label`.
fn derived_document(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    label: Option<&'static str>,
) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(
            ctx,
            "design_parameter_scopes",
            &[(SCOPE, 10, label), (OTHER, 20, None)].map(|(id, record_index, label)| ScopeRecord {
                id: id.to_owned(),
                record_index,
                kind: "Derived Base Feature",
                label: label.map(|value| Label { value, offset: 7 }),
            }),
        )
        .unwrap();
    ir.design.features = vec![
        feature(0, stored(StoredOrigin::Base {}), Some(SCOPE)),
        feature(1, stored(StoredOrigin::Base {}), Some(OTHER)),
    ];
    ir
}

/// The followed derive record of [`SCOPE`] with the source elements
/// `elements`, two of which are bodies.
fn followed(elements: Vec<u64>) -> Followed {
    let derive = DesignExternalDerive {
        record_index: 5,
        source_asset_guid: "11111111-2222-3333-4444-555555555555".into(),
        source_name: "source".into(),
        derived_name: "Derived from source".into(),
        scope_records: vec![10],
        result_count: 1,
        source_targets: elements,
        body_targets: vec![275, 276],
        sketch_targets: Vec::new(),
    };
    let mut followed = Followed {
        root: "Host.f3d".into(),
        ..Followed::default()
    };
    followed
        .documents
        .insert("Host.f3d".into(), vec![(derive, "Source.f3d".into())]);
    followed
        .identities
        .insert("Source.f3d".into(), ExternalDocument::default());
    followed
}

#[test]
fn apply_gives_a_followed_source_a_definition_and_links_the_derive_scope() {
    let ctx = service_decode_context();
    let mut ir = derived_document(&ctx, None);
    let followed = followed(vec![275, 276]);
    let mut losses = vec![F3dLossCode::FeatureDesignOperandOmitted
        .note("feature f3d:model:feature#0: the design operation does not state the source of the derived bodies.")];
    let mut notes = Vec::new();
    apply(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &followed,
        &mut losses,
        &mut notes,
    )
    .unwrap();

    assert_eq!(ir.model.product_definitions.len(), 1);
    let definition = ir.model.product_definitions[0].id.clone();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        ..
    } = &ir.design.features[0].definition.operation
    else {
        panic!("the derive scope feature is linked");
    };
    let Some(Picks::Named(picks)) = link.source.as_ref().map(|source| &source.picks) else {
        panic!("the link states its body selection");
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert!(picks.as_slice().iter().all(|pick| matches!(
        &pick.context,
        Some(PickContext::Definition(context)) if context.definition == definition
    )));
    assert!(matches!(
        &ir.design.features[1].definition.operation,
        FeatureOperation::Stored {
            origin: StoredOrigin::Base {},
            ..
        }
    ));
    assert!(losses.is_empty());
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("1 stored feature(s) linked") && notes[0].contains("external"));
    assert_eq!(
        ir.model.product_definitions[0].label.as_deref(),
        Some("source")
    );
    assert_eq!(
        ir.design.features[0].name.as_deref(),
        Some("Derived from source")
    );
    assert_ne!(
        ir.design.features[1].name.as_deref(),
        Some("Derived from source")
    );
}

#[test]
fn the_timeline_item_of_a_derive_takes_the_label_of_its_scope_before_the_record_name() {
    for (label, name) in [
        (Some("My bracket"), "My bracket"),
        (None, "Derived from source"),
    ] {
        let ctx = service_decode_context();
        let mut ir = derived_document(&ctx, label);
        let kind = crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
        let mut item = feature(
            2,
            FeatureOperation::Native {
                kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).unwrap(),
                marker: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
            Some("f3d:Design/BulkStream.dat:design-feature-timeline#1"),
        );
        item.id = FeatureId::mint("f3d:design:timeline-item#1:5").unwrap();
        // The scope of the derive has no feature of its own.
        ir.design.features = vec![item];
        apply(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &followed(vec![275, 276]),
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(ir.design.features[0].name.as_deref(), Some(name));
        assert!(matches!(
            &ir.design.features[0].definition.operation,
            FeatureOperation::Stored { .. }
        ));
    }
}

#[test]
fn a_derive_keeps_the_scope_label_and_reports_the_elements_that_its_link_leaves_out() {
    let ctx = service_decode_context();
    let mut ir = derived_document(&ctx, Some("My bracket"));
    ir.design.features[0].name = Some("My bracket".into());
    let mut losses = Vec::new();
    apply(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &followed(vec![275, 276, 300, 300]),
        &mut losses,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(ir.design.features[0].name.as_deref(), Some("My bracket"));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::FeatureDesignOperandOmitted.kind());
    assert!(loss.message.contains("does not state 1 source element(s)"));
}

#[test]
fn a_selection_names_source_sketches_beside_bodies() {
    let sketch = SketchId::mint("f3d:derive-0@model:sketch#example@275").unwrap();
    let selection = source_selection(&[300], std::slice::from_ref(&sketch), &definition()).unwrap();
    let Picks::Named(picks) = &selection.picks else {
        panic!("the derive names its source elements");
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert!(picks
        .as_slice()
        .iter()
        .any(|pick| pick.target == PickTarget::Sketch(sketch.clone())));
    assert!(source_selection(&[], std::slice::from_ref(&sketch), &definition()).is_some());
    let repeated = source_selection(&[], &[sketch.clone(), sketch], &definition()).unwrap();
    let Picks::Named(repeated) = &repeated.picks else {
        panic!("the derive names its source elements");
    };
    assert_eq!(repeated.as_slice().len(), 1);
}

#[test]
fn the_timeline_item_of_a_sketch_only_derive_becomes_its_link() {
    let derive_kind = format!(
        "f3d:{}",
        crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE
    );
    let native = |index: usize, kind: &str, suffix: &str| {
        let mut feature = feature(
            index,
            FeatureOperation::Native {
                kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).unwrap(),
                marker: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
            Some(SCOPE),
        );
        feature.id = FeatureId::mint(format!("f3d:design:timeline-item#{index}:{suffix}")).unwrap();
        feature
    };
    let name = derive_kind.strip_prefix("f3d:").unwrap().to_owned();
    let mut features = vec![
        native(0, "other-kind", "202"),
        native(1, &name, "203"),
        native(2, &name, "202"),
    ];
    let selection = source_selection(&[275], &[], &definition()).unwrap();
    assert!(link_timeline_item(&mut features, 202, &selection));
    assert!(matches!(
        &features[0].definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert!(matches!(
        &features[1].definition.operation,
        FeatureOperation::Native { .. }
    ));
    let FeatureOperation::Stored {
        bodies,
        origin: StoredOrigin::Linked(link),
        ..
    } = &features[2].definition.operation
    else {
        panic!("the derive record's timeline item is linked");
    };
    assert!(bodies.is_none());
    assert_eq!(link.source.as_ref(), Some(&selection));
    assert!(!link_timeline_item(&mut features, 999, &selection));
}

#[test]
fn a_derive_note_states_the_file_name_of_a_stored_path() {
    let ctx = service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let source = "D:/invented-account/Cache/Source.f3d";
    let derive = DesignExternalDerive {
        record_index: 5,
        source_asset_guid: "11111111-2222-3333-4444-555555555555".into(),
        source_name: "source".into(),
        derived_name: "Derived from source".into(),
        scope_records: Vec::new(),
        result_count: 1,
        source_targets: Vec::new(),
        body_targets: Vec::new(),
        sketch_targets: Vec::new(),
    };
    let mut followed = Followed {
        root: "Host.f3d".into(),
        ..Followed::default()
    };
    followed
        .documents
        .insert("Host.f3d".into(), vec![(derive, source.into())]);
    followed
        .identities
        .insert(source.into(), ExternalDocument::default());
    let mut losses = Vec::new();
    let mut notes = Vec::new();

    apply(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &followed,
        &mut losses,
        &mut notes,
    )
    .unwrap();

    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("of Host.f3d follows member Source.f3d ("),
        "{}",
        notes[0]
    );
    assert!(!notes[0].contains("invented-account"), "{}", notes[0]);
}
