// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, Link, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::super::timeline::Projected;
use super::{define, definition, definition_id, index, link_items, origin};
use crate::records::feature::derived_context::{
    DesignDerivedContext, DesignDerivedContextScope, DesignDerivedSource,
    DesignDerivedSourceKind::{self, Body, Sketch},
    Wire,
};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const ASSET: &str = "11111111-2222-4333-8444-555555555555";

/// A source element: its kind, its record, and whether it is in the source
/// document.
type Element = (DesignDerivedSourceKind, u64, Option<bool>);
const IN: Option<bool> = Some(true);
const VERSION: &str = "urn:adsk.wipprod:fs.file:vf.SourceKey?version=17";

/// A derive record of `Source v17` whose scopes name the elements `scopes`.
fn context(record_index: u32, scopes: &[&[Option<Element>]]) -> DesignDerivedContext {
    DesignDerivedContext::try_from(Wire {
        id: format!("{STREAM}:design-derived-context#{record_index}"),
        byte_offset: u64::from(record_index),
        record_index,
        ordinal: 1,
        source_name: "Source v17".to_owned(),
        source_asset: Some(ASSET.to_owned()),
        source_version_urn: Some(VERSION.to_owned()),
        scopes: (record_index + 1..)
            .zip(scopes)
            .map(|(scope_record_index, sources)| DesignDerivedContextScope {
                scope_record_index,
                sources: sources
                    .iter()
                    .map(|source| {
                        source.map(
                            |(kind, record_index, in_source_document)| DesignDerivedSource {
                                kind,
                                record_index,
                                in_source_document,
                            },
                        )
                    })
                    .collect(),
            })
            .collect(),
    })
    .unwrap()
}

/// The link of `context`, and what it leaves unread.
fn link(context: &DesignDerivedContext) -> Option<(Link, &'static str)> {
    origin(context).map(|(origin, unread)| match origin {
        StoredOrigin::Linked(link) => (*link, unread),
        other => panic!("a link: {other:?}"),
    })
}

fn feature(record: u32, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id: FeatureId::mint(format!("f3d:model:feature#{record}")).unwrap(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}

fn native() -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "item").unwrap(),
        marker: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

#[test]
fn each_source_body_in_the_source_document_is_one_pick_of_the_link() {
    let context = context(
        40,
        &[
            &[Some((Body, 855, IN))],
            &[
                Some((Body, 857, IN)),
                Some((Body, 855, IN)),
                Some((Body, 856, IN)),
            ],
        ],
    );
    let (link, unread) = link(&context).expect("a link");
    assert_eq!(unread, "the frame of the derived bodies");
    assert!(link.document.is_none() && link.transform.is_none() && link.scale.is_none());
    assert_eq!(
        link.native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(context.id.as_str())
    );
    let Picks::Named(picks) = &link.source.as_ref().expect("source picks").picks else {
        panic!("the record names its bodies");
    };
    let records = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let Some(PickContext::Definition(document)) = &pick.context else {
                panic!("a source body is in the source document");
            };
            assert_eq!(document.definition, definition_id(&context));
            match &pick.native.as_ref().unwrap().value {
                NativeNameValue::Integers(record) => record.clone(),
                other => panic!("{other:?}"),
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(records, [vec![855], vec![856], vec![857]]);
}

#[test]
fn a_record_that_names_no_body_links_the_document() {
    let scopes: [&[&[Option<Element>]]; 5] =
        [&[], &[&[]], &[&[None]], &[&[], &[None]], &[&[None; 2]]];
    for scopes in scopes {
        let context = context(40, scopes);
        let (link, unread) = link(&context).expect("a link");
        assert_eq!(
            unread,
            "the source bodies and the frame of the derived bodies"
        );
        assert!(link.source.is_none());
        assert_eq!(
            link.document.expect("the document").definition,
            definition_id(&context)
        );
    }
}

#[test]
fn a_source_that_is_not_a_body_of_the_source_document_gives_no_link() {
    let inside = Some((Body, 855, IN));
    for other in [
        Some((Body, 856, Some(false))),
        Some((Body, 856, None)),
        Some((Sketch, 856, IN)),
        None,
    ] {
        let scopes: [&[&[Option<Element>]]; 2] = [&[&[inside, other]], &[&[inside], &[other]]];
        for scopes in scopes {
            assert!(link(&context(40, scopes)).is_none(), "{other:?}");
        }
    }
    assert!(link(&context(40, &[&[inside], &[]])).is_none());
}

fn linked(feature: &Feature) -> bool {
    matches!(
        &feature.definition.operation,
        FeatureOperation::Stored {
            bodies: None,
            origin: StoredOrigin::Linked(_),
            ..
        }
    )
}

#[test]
fn only_the_native_item_of_a_record_without_a_scope_becomes_a_link() {
    let contexts = [context(40, &[]), context(50, &[&[None]])];
    let mut projected = Projected::default();
    for (record, operation) in [
        (40, native()),
        (50, native()),
        (60, native()),
        (41, FeatureOperation::unresolved(OperationFamily::Pattern)),
    ] {
        let feature = feature(record, operation);
        let item = if record == 41 { 40 } else { u64::from(record) };
        projected
            .items
            .insert(feature.id.clone(), (STREAM.to_owned(), item));
        projected.features.push(feature);
    }
    let elsewhere = feature(42, native());
    projected.items.insert(
        elsewhere.id.clone(),
        ("f3d:Other/BulkStream.dat".to_owned(), 40),
    );
    projected.features.push(elsewhere);
    let mut documents = BTreeMap::from([(String::new(), projected)]);
    link_items(&mut documents, &index(&contexts));
    let states = documents[""]
        .features
        .iter()
        .map(linked)
        .collect::<Vec<_>>();
    assert_eq!(states, [true, false, false, false, false]);
}

#[test]
fn each_linked_source_document_has_one_external_definition() {
    let ctx = service_decode_context();
    let mut contexts = [40, 50, 60, 70, 80].map(|record| context(record, &[]));
    contexts[2].source_name = "Other v2".to_owned();
    contexts[3].source_version_urn = Some(VERSION.replace("17", "18"));
    contexts[4].source_name = "Unlinked v1".to_owned();
    let mut ir = CadIr::empty();
    for context in &contexts[..4] {
        ir.design.features.push(feature(
            context.record_index,
            FeatureOperation::Stored {
                bodies: None,
                tessellations: Vec::new(),
                origin: origin(context).unwrap().0,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        ));
    }
    define(&ctx, &mut ir, &contexts).unwrap();
    let defined = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(defined, [0, 2, 3].map(|at| definition_id(&contexts[at])));
}

/// The name, the document identity, the version, and the mark of the
/// definition of the source document of a record that stores `version`.
fn stated(version: Option<&str>) -> (Option<String>, [Option<String>; 2], Option<Unstated>) {
    let mut context = context(40, &[]);
    context.source_version_urn = version.map(str::to_owned);
    let definition = definition(&context);
    let Storage::External(document) = definition.storage else {
        panic!("the source document was not read");
    };
    assert!(document.path.is_none() && document.stamp.is_none() && document.object.is_none());
    (
        definition.source_name,
        [document.document_id, document.version]
            .map(|identity| identity.map(|identity| identity.as_str().to_owned())),
        definition.unstated,
    )
}

#[test]
fn the_document_identity_is_the_lineage_of_the_stored_version() {
    assert_eq!(
        stated(Some(VERSION)),
        (
            Some("Source v17".to_owned()),
            [
                Some("urn:adsk.wipprod:dm.lineage:SourceKey".to_owned()),
                Some(VERSION.to_owned())
            ],
            None
        )
    );
}

#[test]
fn a_source_document_without_a_lineage_is_marked_and_states_no_asset_as_one() {
    let name = Some("Source v17".to_owned());
    let unread = Some(Unstated::Members);
    assert_eq!(stated(None), (name.clone(), [None, None], unread));
    for version in [
        "urn:example:file?version=17",
        "urn:adsk.wipprod:fs.file:vf.?version=17",
        "urn:adsk.wipprod:fs.file:vf.SourceKey",
        "urn:adsk.wipprod:fs.file:vf.SourceKey?version=",
        "urn:adsk.wipprod:fs.file:vf.SourceKey?version=a",
    ] {
        assert_eq!(
            stated(Some(version)),
            (name.clone(), [None, Some(version.to_owned())], unread)
        );
    }
}
