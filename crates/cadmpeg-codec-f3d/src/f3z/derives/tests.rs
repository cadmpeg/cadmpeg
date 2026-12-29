// SPDX-License-Identifier: Apache-2.0

use super::{apply, link_features, Followed};
use crate::design::decode::external_derive::DesignExternalDerive;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::ExternalDocument;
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
        notes[0].contains("of \"Host.f3d\" follows member \"Source.f3d\" ("),
        "{}",
        notes[0]
    );
    assert!(!notes[0].contains("invented-account"), "{}", notes[0]);
}

#[test]
fn apply_removes_derived_source_when_another_operand_remains() {
    let ctx = service_decode_context();
    for (initial, expected) in [
        (
            "feature f3d:model:feature#0: the design operation does not state the source of the derived bodies, the bodies of the other components.",
            "feature f3d:model:feature#0: the design operation does not state the bodies of the other components.",
        ),
        (
            "feature f3d:model:feature#0: the design operation does not state the source and the frame of the derived bodies, the bodies of the other components.",
            "feature f3d:model:feature#0: the design operation does not state the frame of the derived bodies, the bodies of the other components.",
        ),
    ] {
        let mut ir = derived_document(&ctx, None);
        let followed = followed(vec![275, 276]);
        let mut losses = vec![F3dLossCode::FeatureDesignOperandOmitted.note(initial)];
        apply(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            &followed,
            &mut losses,
            &mut Vec::new(),
        )
        .unwrap();
        let [loss] = losses.as_slice() else {
            panic!("expected one remaining loss, got {losses:?}");
        };
        assert_eq!(loss.message, expected);
    }
}

#[test]
fn apply_prunes_unlinked_external_definitions() {
    let ctx = service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let held_id = ProductDefinitionId::mint("f3d:model:product-definition#held").unwrap();
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            held_id.clone(),
            cadmpeg_ir::products::Storage::External(ExternalDocument::default()),
        ));
    let mut followed = followed(vec![275, 276]);
    followed
        .identities
        .insert("Unlinked.f3d".into(), ExternalDocument::default());
    let mut losses = Vec::new();
    apply(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        &followed,
        &mut losses,
        &mut Vec::new(),
    )
    .unwrap();
    let ids: Vec<&str> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(ids, vec![held_id.as_str()]);
}

#[test]
fn unique_path_rejects_two_distinct_paths_and_accepts_duplicates() {
    use super::unique_path;
    assert_eq!(unique_path(["b.f3d"]), Some("b.f3d"));
    assert_eq!(unique_path(["b.f3d", "b.f3d"]), Some("b.f3d"));
    assert_eq!(unique_path(["a.f3d", "b.f3d"]), None);
    assert_eq!(unique_path(std::iter::empty()), None);
}
