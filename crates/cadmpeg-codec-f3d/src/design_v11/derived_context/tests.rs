// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, Link, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{CadIr, Exactness};

use super::super::exactness::{Mark, MarkOwner};
use super::super::timeline::Projected;
use super::{define, definition, definition_id, index, link_items, linked, unite, Context, Linked};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::derived_base::{
    DesignDerivedBaseOwner, DesignDerivedBaseSource,
};
use cadmpeg_f3d_native::records::feature::derived_context::{
    DesignDerivedContext, DesignDerivedContextScope, DesignDerivedListed, DesignDerivedSource,
    DesignDerivedSourceKind::{self, Body, Component, Occurrence, Sketch},
    Wire,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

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
        external_derived: false,
        empty_body_container: false,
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
                        source.map(|(kind, record_index, matches_source_identity)| {
                            DesignDerivedSource {
                                kind,
                                record_index,
                                matches_source_identity,
                                other_identity: None,
                            }
                        })
                    })
                    .collect(),
            })
            .collect(),
        component_scopes: Vec::new(),
        component_sources: Vec::new(),
        listed_sources: Vec::new(),
    })
    .unwrap()
}

/// A derive record that inserts two components of `Source v17`.
fn component_context(record_index: u32) -> DesignDerivedContext {
    let mut context = context(record_index, &[]);
    context.external_derived = true;
    context.source_version_urn = None;
    context.component_scopes = vec![record_index + 1, record_index + 2];
    let element = |kind, record_index| DesignDerivedSource {
        kind,
        record_index,
        matches_source_identity: IN,
        other_identity: None,
    };
    context.component_sources = vec![vec![element(Occurrence, 77)], vec![element(Occurrence, 78)]];
    context.listed_sources = vec![DesignDerivedListed {
        source: element(Component, 79),
        local_record_index: 600,
    }];
    context
}

/// The records of the scopes of `context`.
fn all(context: &DesignDerivedContext) -> BTreeSet<u32> {
    let scopes = context.scopes.iter();
    scopes.map(|scope| scope.scope_record_index).collect()
}

/// The link of `context` for its scopes `led`, what it does not state of the
/// source, and the elements that its selection leaves out. The field that its
/// assumption names is stated.
fn link(
    context: &DesignDerivedContext,
    led: &BTreeSet<u32>,
) -> (Link, Vec<&'static str>, Vec<&'static str>) {
    let Linked {
        origin,
        unread,
        unstated,
        assumed,
        field,
    } = linked(
        context,
        &Context::new(context).scopes(led.iter().copied()).unwrap(),
    );
    let form = if context.external_derived {
        "the derive record is read in the layout that its `history.external-derive-layout-assumed` loss states"
    } else {
        "the derive record is read in the form that the version of its base type is assumed to select"
    };
    let document = "the document \"Source v17\" that it names as the source of the derive";
    let read = if field == "value.origin.source" {
        format!("{form}, {document}, and the bodies with the source identity of its root component as the source bodies")
    } else {
        format!("{form}, and {document}")
    };
    assert_eq!(assumed, format!("{read} (DR-4509)"));
    let operation = stored(origin.clone());
    let value = cadmpeg_core::serde_erase::json::to_value(&operation).unwrap();
    let path = format!("/{}", field.replace('.', "/"));
    assert!(value.pointer(&path).is_some(), "{path}: {value}");
    match origin {
        StoredOrigin::Linked(link) => (*link, unread, unstated),
        other => panic!("a link: {other:?}"),
    }
}

fn stored(origin: StoredOrigin) -> FeatureOperation {
    FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }
}

fn feature(record: u32, operation: FeatureOperation) -> Feature {
    Feature::new(
        FeatureId::mint(format!("f3d:model:feature#{record}")).unwrap(),
        FeatureDefinition::new(operation),
    )
}

fn native() -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "item").unwrap(),
        marker: None,
        geometry: None,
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
    let (link, unread, unstated) = link(&context, &all(&context));
    assert!(unread.is_empty() && unstated.is_empty());
    assert!(link.document.is_none() && link.transform.is_none() && link.scale.is_none());
    assert_eq!(link.associative, None);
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

/// The record of each body that `link` selects. `None` where it selects none.
fn picked(link: &Link) -> Option<Vec<i64>> {
    let Picks::Named(picks) = &link.source.as_ref()?.picks else {
        return None;
    };
    let record = |value: &NativeNameValue| match value {
        NativeNameValue::Integers(record) => record[0],
        other => panic!("{other:?}"),
    };
    let picks = picks.as_slice().iter();
    Some(
        picks
            .map(|pick| record(&pick.native.as_ref().unwrap().value))
            .collect(),
    )
}

const NONE: &str = "the source bodies (the derive record names none for the feature)";
const ABSENT: &str =
    "the source body of a scope or of a reference of a scope (the derive record names none)";

#[test]
fn a_record_that_names_no_body_links_the_document() {
    let scopes: [&[&[Option<Element>]]; 5] =
        [&[], &[&[]], &[&[None]], &[&[], &[None]], &[&[None; 2]]];
    for scopes in scopes {
        let context = context(40, scopes);
        let (link, unread, unstated) = link(&context, &all(&context));
        assert!(link.source.is_none());
        let document = link.document.expect("the document");
        assert_eq!(document.definition, definition_id(&context));
        assert_eq!((unread, unstated), (vec![NONE], Vec::new()));
    }
}

#[test]
fn a_listed_element_stays_beside_the_selected_bodies() {
    let mut context = context(40, &[&[Some((Body, 855, IN))]]);
    context.listed_sources = component_context(40).listed_sources;
    context.external_derived = true;
    let (link, unread, unstated) = link(&context, &all(&context));
    assert_eq!(picked(&link), Some(vec![855]));
    let listed = "the source components and joints that the derive record lists";
    assert_eq!((unread, unstated), (Vec::new(), vec![listed]));
}

#[test]
fn the_item_of_a_derive_of_components_names_what_its_link_leaves_out() {
    let contexts = [component_context(40)];
    let item = feature(40, native());
    let mut projected = Projected::default();
    projected
        .items
        .insert(item.id.clone(), (STREAM.to_owned(), 40));
    projected.features.push(item.clone());
    let mut documents = BTreeMap::from([(String::new(), projected)]);
    let (mut marks, mut incomplete, mut losses) = (Vec::new(), BTreeSet::new(), Vec::new());
    link_items(
        &mut documents,
        &index(&contexts),
        &[],
        (&mut marks, &mut incomplete),
        &mut losses,
    );
    let FeatureOperation::Stored {
        bodies: None,
        origin: StoredOrigin::Linked(link),
        ..
    } = &documents[""].features[0].definition.operation
    else {
        panic!("a link");
    };
    assert_eq!(
        link.source.as_ref().map(|source| &source.picks),
        Some(&Picks::Unread)
    );
    let document = link.document.as_ref().expect("the document");
    assert_eq!(document.definition, definition_id(&contexts[0]));
    assert_eq!(incomplete, BTreeSet::from([item.id.clone()]));
    let assumed = linked(&contexts[0], &[]).assumed;
    assert_eq!(
        losses,
        [
            super::super::omitted_operands_loss(
                &item.id,
                [
                    "the source components and joints that the derive record lists",
                    "the source occurrences and the scopes that insert them",
                    "the frame of the derived bodies",
                    "the associativity of the link",
                ],
            ),
            F3dLossCode::FeatureDerivedSourceAssumed
                .note(format!("feature {}: {assumed}.", item.id))
                .with_entity(item.id.as_str()),
        ]
    );
}

#[test]
fn an_element_that_is_no_body_of_the_source_document_stays_beside_the_selection() {
    let inside = Some((Body, 855, IN));
    for (other, element) in [
        (
            (Body, 856, Some(false)),
            "a source body with another source identity",
        ),
        ((Sketch, 856, IN), "a source sketch"),
        (
            (Body, 1 << 63, IN),
            "a source body whose record index exceeds the range of a name",
        ),
        (
            (Body, 856, None),
            "a source body whose document the derive record does not settle",
        ),
    ] {
        let other = Some(other);
        let scopes: [&[&[Option<Element>]]; 3] = [
            &[&[inside, other]],
            &[&[other], &[inside]],
            &[&[other, other], &[inside]],
        ];
        for scopes in scopes {
            let context = context(40, scopes);
            let (link, unread, unstated) = link(&context, &all(&context));
            assert_eq!(picked(&link), Some(vec![855]), "{element}");
            assert!(link.document.is_none());
            assert_eq!((unread, unstated), (Vec::new(), vec![element]));
        }
        // The record names elements, and none of them is selected.
        let context = context(40, &[&[other, None]]);
        let (link, unread, unstated) = link(&context, &all(&context));
        assert_eq!(link.source.unwrap().picks, Picks::Unread);
        let document = link.document.expect("the document");
        assert_eq!(document.definition, definition_id(&context));
        assert_eq!((unread, unstated), (vec![ABSENT, element], Vec::new()));
    }
}

#[test]
fn a_scope_or_a_reference_without_a_source_leaves_the_other_bodies_selected() {
    let inside = Some((Body, 855, IN));
    let scopes: [&[&[Option<Element>]]; 3] =
        [&[&[inside, None]], &[&[inside], &[]], &[&[None], &[inside]]];
    for scopes in scopes {
        let context = context(40, scopes);
        let (link, unread, unstated) = link(&context, &all(&context));
        assert_eq!(picked(&link), Some(vec![855]));
        assert_eq!((unread, unstated), (vec![ABSENT], Vec::new()));
    }
}

#[test]
fn the_sources_of_a_scope_that_the_feature_does_not_hold_are_no_picks() {
    let context = context(
        40,
        &[&[Some((Body, 855, IN))], &[Some((Body, 856, IN))], &[]],
    );
    let of = |led: &[u32]| {
        let (link, unread, _) = link(&context, &led.iter().copied().collect());
        (picked(&link), unread)
    };
    assert_eq!(of(&[41]), (Some(vec![855]), Vec::new()));
    assert_eq!(of(&[42]), (Some(vec![856]), Vec::new()));
    assert_eq!(of(&[41, 42]), (Some(vec![855, 856]), Vec::new()));
    assert_eq!(of(&[43]), (None, vec![NONE]));
}

#[test]
fn the_scopes_of_a_feature_stay_in_the_order_of_the_record() {
    let mut context = context(40, &[&[], &[], &[]]);
    context.scopes.rotate_left(1);
    let of = |led: &[u32]| {
        let scopes = Context::new(&context).scopes(led.iter().copied())?;
        let records = scopes.iter().map(|scope| scope.scope_record_index);
        Some(records.collect::<Vec<_>>())
    };
    assert_eq!(of(&[41, 42, 43]), Some(vec![42, 43, 41]));
    assert_eq!(of(&[41, 43, 41]), Some(vec![43, 41]));
    assert_eq!(of(&[41, 44]), None);
}

fn derived_scope(stream: &str, record: u32) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#{record}"),
        DesignFeatureKind::native("Derived Base Feature"),
        record,
    )
    .unwrap()
}

/// A source-pair scope that no history captures and that stores no state.
fn source_pair_scope(record: u32, owner: u64) -> DesignParameterScope {
    let located = |value| Located { value, offset: 0 };
    let mut scope = derived_scope(STREAM, record);
    scope.derived_base_source = Some(DesignDerivedBaseSource {
        parameter_body: located(1),
        result_body: located(7),
        owner_record: located(owner),
        source_body: located(2),
        result_repeat_offset: 0,
        snapshot: None,
    });
    scope
}

fn owned_scope(stream: &str, record: u32, owner: u32) -> DesignParameterScope {
    let mut scope = derived_scope(stream, record);
    scope.derived_base_owner = Some(DesignDerivedBaseOwner {
        record_index: Located {
            value: owner,
            offset: 0,
        },
        repeat_offset: 0,
        result_body: None,
    });
    scope
}

#[test]
fn only_the_native_item_of_a_record_without_a_scope_becomes_a_link() {
    let contexts = [
        context(40, &[]),
        context(50, &[&[None]]),
        context(70, &[]),
        context(80, &[]),
        context(90, &[]),
    ];
    let mut projected = Projected::default();
    for (record, item, stream, operation) in [
        (40, 40, STREAM, native()),
        (50, 50, STREAM, native()),
        (60, 60, STREAM, native()),
        (70, 70, STREAM, native()),
        (80, 80, STREAM, native()),
        (90, 90, STREAM, native()),
        (
            41,
            40,
            STREAM,
            FeatureOperation::unresolved(OperationFamily::Pattern),
        ),
        (42, 40, "f3d:Other/BulkStream.dat", native()),
    ] {
        let feature = feature(record, operation);
        projected
            .items
            .insert(feature.id.clone(), (stream.to_owned(), item));
        projected.features.push(feature);
    }
    let mut documents = BTreeMap::from([(String::new(), projected)]);
    let (mut marks, mut incomplete, mut losses) = (Vec::new(), BTreeSet::new(), Vec::new());
    link_items(
        &mut documents,
        &index(&contexts),
        &[
            owned_scope(STREAM, 71, 70),
            source_pair_scope(91, 90),
            owned_scope("f3d:Other/BulkStream.dat", 81, 80),
        ],
        (&mut marks, &mut incomplete),
        &mut losses,
    );
    let changed = documents[""]
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Stored {
                    bodies: None,
                    origin: StoredOrigin::Linked(_),
                    ..
                }
            )
        })
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    let expected = [40, 80].map(|record| feature(record, native()).id);
    assert_eq!(changed, expected);
    assert_eq!(incomplete, BTreeSet::from(expected.clone()));
    assert_eq!(
        marks,
        expected.clone().map(|feature| Mark {
            owner: MarkOwner::Feature(feature),
            field: "value.origin.document".to_owned(),
            exactness: Exactness::Inferred,
        })
    );
    let expected = expected
        .iter()
        .flat_map(|feature| {
            let assumed = linked(&contexts[0], &[]).assumed;
            [
                super::super::omitted_operands_loss(
                    feature,
                    [
                        "the source bodies (the derive record names none for the feature)",
                        "the frame of the derived bodies",
                        "the associativity of the link",
                    ],
                ),
                F3dLossCode::FeatureDerivedSourceAssumed
                    .note(format!("feature {feature}: {assumed}."))
                    .with_entity(feature.as_str()),
            ]
        })
        .collect::<Vec<_>>();
    assert_eq!(losses, expected);
}

#[test]
fn an_item_states_an_empty_body_list_only_where_the_file_lists_no_body() {
    let mut empty = context(40, &[]);
    empty.empty_body_container = true;
    for (context, stated) in [
        (empty, true),
        (context(40, &[]), false),
        (component_context(40), false),
    ] {
        let mut projected = Projected::default();
        let item = feature(40, native());
        let key = (STREAM.to_owned(), 40);
        projected.items.insert(item.id.clone(), key);
        projected.features.push(item);
        let mut documents = BTreeMap::from([(String::new(), projected)]);
        let (mut marks, mut incomplete, mut losses) = (Vec::new(), BTreeSet::new(), Vec::new());
        link_items(
            &mut documents,
            &index(&[context]),
            &[],
            (&mut marks, &mut incomplete),
            &mut losses,
        );
        let operation = &documents[""].features[0].definition.operation;
        let FeatureOperation::Stored { bodies, .. } = operation else {
            panic!("a stored feature: {operation:?}");
        };
        assert_eq!(*bodies, stated.then(Vec::new));
        let omitted = losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureDesignOperandOmitted.kind())
            .expect("the omitted operands");
        let names_frame = omitted.message.contains("the frame of the derived bodies");
        assert_eq!(names_frame, !stated, "{}", omitted.message);
        let assumed = losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureDerivedSourceAssumed.kind())
            .expect("the assumed readings");
        let names_container = assumed.message.contains("empty Body container");
        assert_eq!(names_container, stated, "{}", assumed.message);
    }
}

/// A design with one feature for each of `contexts`, linked to its source.
fn design(contexts: &[DesignDerivedContext]) -> CadIr {
    let mut ir = CadIr::empty();
    for context in contexts {
        let origin = linked(context, &context.scopes.iter().collect::<Vec<_>>()).origin;
        let feature = feature(context.record_index, stored(origin));
        ir.design.features.push(feature);
    }
    ir
}

fn defined(ir: &CadIr) -> Vec<ProductDefinitionId> {
    let definitions = &ir.model.product_definitions;
    definitions.iter().map(|row| row.id.clone()).collect()
}

/// The definitions that the link of each feature names.
fn named(ir: &CadIr) -> Vec<ProductDefinitionId> {
    let mut named = Vec::new();
    for feature in &ir.design.features {
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &feature.definition.operation
        else {
            panic!("a link: {feature:?}");
        };
        named.extend(link.document.iter().map(|row| row.definition.clone()));
        let Some(source) = &link.source else { continue };
        let Picks::Named(picks) = &source.picks else {
            panic!("named picks");
        };
        for pick in picks.as_slice() {
            let Some(PickContext::Definition(document)) = &pick.context else {
                panic!("a pick in a document");
            };
            named.push(document.definition.clone());
        }
    }
    named
}

/// The definitions of records that `change` alters, by the first record of
/// each, and the losses.
fn definitions_of<const N: usize>(
    records: [u32; N],
    change: impl Fn(&mut [DesignDerivedContext; N]),
) -> (Vec<usize>, Vec<LossNote>) {
    let mut contexts = records.map(|record| context(record, &[]));
    change(&mut contexts);
    let mut ir = design(&contexts);
    let mut losses = Vec::new();
    define(&service_decode_context(), &mut ir, &contexts, &mut losses).unwrap();
    let named = named(&ir);
    let found = defined(&ir)
        .iter()
        .map(|id| named.iter().position(|named| named == id).unwrap())
        .collect();
    (found, losses)
}

#[test]
fn the_records_of_one_cloud_file_version_share_one_definition() {
    let (found, losses) = definitions_of([40, 50, 60, 70], |contexts| {
        contexts[1].source_name = "Other v17".to_owned();
        contexts[2].source_asset = None;
        contexts[3].source_version_urn = Some(VERSION.replace("17", "18"));
    });
    assert_eq!(found, [0, 3]);
    assert_eq!(losses, [shared(50, "Other v17", "another name", 40)]);
}

#[test]
fn a_message_names_a_document_whose_stored_name_is_a_path_without_its_folders() {
    let path = "C:\\Users\\Somebody\\Other v17";
    let (_, losses) = definitions_of([40, 50], |contexts| {
        contexts[1].source_name = path.to_owned();
    });
    assert_eq!(losses, [shared(50, "Other v17", "another name", 40)]);
    for source in [None, Some((DesignDerivedSourceKind::Body, 855, IN))] {
        let mut record = context(40, &[&[source]]);
        record.source_name = path.to_owned();
        let link = linked(&record, &Context::new(&record).scopes([41]).unwrap());
        assert!(
            link.assumed.contains("the document \"Other v17\""),
            "{}",
            link.assumed
        );
        assert!(!link.assumed.contains("Somebody"), "{}", link.assumed);
    }
}

/// The loss of the record `record`, whose document `name` has `other` than
/// that of the record `first` of its version.
fn shared(record: u32, name: &str, other: &str, first: u32) -> LossNote {
    let [id, first] = [record, first].map(|record| context(record, &[]).id);
    F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
        "derive record {id}: the document {name:?} has {other} than the document \"Source v17\" of derive record {first} with the same stored version, and both are read as one (DR-4509)."
    ))
}

#[test]
fn a_loss_names_each_record_of_a_shared_version_with_another_asset() {
    let (found, losses) = definitions_of([40, 50, 60], |contexts| {
        contexts[0].source_asset = Some("AAAAAAAA-2222-4333-8444-555555555555".to_owned());
        contexts[1].source_asset = Some("aaaaaaaa-2222-4333-8444-555555555555".to_owned());
        contexts[2].source_name = "Other v17".to_owned();
    });
    assert_eq!(found, [0]);
    assert_eq!(
        losses,
        [
            shared(60, "Other v17", "another name", 40),
            shared(60, "Other v17", "another asset GUID", 40)
        ]
    );
    let (_, losses) = definitions_of([40, 50], |contexts| {
        contexts[1].source_asset = Some("aaaaaaaa-2222-4333-8444-555555555555".to_owned());
    });
    assert_eq!(losses, [shared(50, "Source v17", "another asset GUID", 40)]);
    // The first record stores no asset GUID.
    let (found, losses) = definitions_of([40, 50, 60, 70], |contexts| {
        contexts[0].source_asset = None;
        contexts[2].source_asset = Some("aaaaaaaa-2222-4333-8444-555555555555".to_owned());
    });
    assert_eq!(found, [0]);
    assert_eq!(losses, [shared(60, "Source v17", "another asset GUID", 50)]);
}

#[test]
fn the_records_of_one_asset_and_name_share_one_definition() {
    let asset = "aaaaaaaa-2222-4333-8444-555555555555";
    let (found, losses) = definitions_of([40, 50, 60, 70], |contexts| {
        for context in contexts.iter_mut() {
            context.source_version_urn = None;
            context.source_asset = Some(asset.to_owned());
        }
        contexts[1].source_asset = Some(asset.to_ascii_uppercase());
        contexts[2].source_name = "Source v18".to_owned();
        contexts[3].source_asset = Some(ASSET.to_owned());
    });
    assert_eq!(found, [0, 2, 3]);
    assert_eq!(losses, [unversioned("the name and the asset GUID")]);
}

/// The loss of the record 50, which shares `what` with the record 40.
fn unversioned(what: &str) -> LossNote {
    let [first, second] = [40, 50].map(|record| context(record, &[]).id);
    F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
        "derive record {second}: the document \"Source v17\" has {what} of the document \"Source v17\" of derive record {first} and no stored version, and both are read as one (DR-4509)."
    ))
}

#[test]
fn the_records_that_store_only_one_name_share_one_definition() {
    let (found, losses) = definitions_of([40, 50, 60, 70], |contexts| {
        for context in contexts.iter_mut() {
            context.source_version_urn = None;
            context.source_asset = None;
        }
        contexts[2].source_name = "Source v18".to_owned();
        contexts[3].source_asset = Some(ASSET.to_owned());
    });
    assert_eq!(found, [0, 2, 3]);
    assert_eq!(losses, [unversioned("the name")]);
}

#[test]
fn a_record_that_no_feature_links_defines_no_document() {
    let mut contexts = [40, 50].map(|record| context(record, &[]));
    contexts[1].source_version_urn = Some(VERSION.replace("17", "18"));
    let mut ir = design(&contexts[..1]);
    define(
        &service_decode_context(),
        &mut ir,
        &contexts,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(defined(&ir), [definition_id(&contexts[0])]);
}

/// The definition `key` of the source document at `version`, which the
/// decode read where `read` holds.
fn held(key: &str, version: Option<&str>, read: bool) -> ProductDefinition {
    let document = ExternalDocument {
        document_id: NonBlankString::new("urn:adsk.wipprod:dm.lineage:SourceKey"),
        version: version.and_then(NonBlankString::new),
        ..ExternalDocument::default()
    };
    let storage = if read {
        Storage::File {
            document,
            source: None,
        }
    } else {
        Storage::External(document)
    };
    let id = ProductDefinitionId::mint(format!("f3d:model:product-definition#{key}")).unwrap();
    let mut definition = ProductDefinition::new(id, storage);
    definition.label = Some(format!("Label {key}"));
    definition
}

/// Two linked records of one document, one of which picks two bodies.
fn two_records() -> [DesignDerivedContext; 2] {
    [
        context(40, &[]),
        context(50, &[&[Some((Body, 855, IN)), Some((Body, 856, IN))]]),
    ]
}

/// The design of `two_records` beside the definitions `held`, after its
/// derives take the definitions that it has.
fn united(held: Vec<ProductDefinition>, archive: bool) -> (CadIr, Vec<LossNote>) {
    let contexts = two_records();
    let mut ir = design(&contexts);
    ir.model.product_definitions = held;
    let mut losses = Vec::new();
    define(&service_decode_context(), &mut ir, &contexts, &mut losses).unwrap();
    unite(&mut ir, archive, &mut losses).unwrap();
    (ir, losses)
}

#[test]
fn a_derive_links_the_definition_that_the_document_has_of_its_source() {
    let identity = |row: &mut ProductDefinition, value: Option<&str>| {
        let (Storage::File { document, .. } | Storage::External(document)) = &mut row.storage
        else {
            panic!("a document: {row:?}");
        };
        document.document_id = value.and_then(NonBlankString::new);
    };
    let external = held("external", Some(VERSION), false);
    let mut unnamed = external.clone();
    identity(&mut unnamed, None);
    unnamed.label = None;
    let mut other = external.clone();
    identity(&mut other, Some("urn:adsk.wipprod:dm.lineage:OtherKey"));
    let newer = held("newer", Some(&VERSION.replace("17", "18")), true);
    let own = definition_id(&two_records()[0]);
    let apart = |archive: bool| {
        let tail = if archive {
            ", although a member of the archive can hold it"
        } else {
            ""
        };
        F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
            "no other definition is read as the derive source \"Source v17\", which stays an external document of its own{tail}. The decoder does not compare the derived references that no other derive links (DR-4509)."
        ))
    };
    let by_version = |shown: &str| {
        F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
            "the derive links the external document {shown} as the source \"Source v17\" by its stored version URN alone (DR-4509)."
        ))
    };
    for (rows, archive, target, expected) in [
        (
            vec![external.clone()],
            false,
            &external.id,
            by_version("\"Label external\""),
        ),
        (
            vec![external.clone()],
            true,
            &external.id,
            by_version("\"Label external\""),
        ),
        (
            vec![unnamed.clone()],
            false,
            &unnamed.id,
            by_version("without a name"),
        ),
        (vec![other], false, &own, apart(false)),
        (vec![held("latest", None, false)], false, &own, apart(false)),
        (vec![newer.clone()], false, &own, apart(false)),
        (vec![newer], true, &own, apart(true)),
        (Vec::new(), false, &own, apart(false)),
    ] {
        let (ir, losses) = united(rows.clone(), archive);
        assert_eq!(losses, [expected], "{rows:?}");
        assert_eq!(named(&ir), vec![target.clone(); 3]);
        let mut defines = rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
        if *target == own {
            defines.push(own.clone());
        }
        assert_eq!(defined(&ir), defines);
    }
}

#[test]
fn a_loss_names_the_definitions_that_state_one_source_version() {
    // The first document that the decode read goes before the others.
    for (read, order) in [
        ([false, false, false], [0, 1, 2]),
        ([true, true, true], [0, 1, 2]),
        ([false, true, true], [1, 2, 0]),
        ([false, false, true], [2, 0, 1]),
    ] {
        let mut keys = 0..;
        let rows = read.map(|read| held(&keys.next().unwrap().to_string(), Some(VERSION), read));
        let ids = rows.clone().map(|row| row.id);
        let (ir, losses) = united(rows.to_vec(), false);
        let first = &ids[order[0]];
        assert_eq!(named(&ir), vec![first.clone(); 3]);
        assert_eq!(defined(&ir), ids);
        let [first, second, third] = order.map(|at| {
            let kind = if read[at] {
                "document"
            } else {
                "external document"
            };
            format!("{kind} \"Label {at}\"")
        });
        assert_eq!(
            losses,
            [F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
                "the derive links the {first} as the source \"Source v17\" by its stored version URN alone, and these definitions have the same one: {second}, {third} (DR-4509)."
            ))]
        );
    }
}

/// The folders of a stored path can name a person.
#[test]
fn a_loss_names_a_document_by_the_file_name_of_its_path() {
    let paths = [
        "folder-a/Source.f3d",
        "folder-b/Source.f3d",
        "folder-c/Other.f3d",
    ];
    let at = |key: &str, path: &str, read: bool| {
        let mut row = held(key, Some(VERSION), read);
        let (Storage::File { document, .. } | Storage::External(document)) = &mut row.storage
        else {
            panic!("a document: {row:?}");
        };
        document.path = NonBlankString::new(path);
        row
    };
    let message = |rows: &[ProductDefinition]| {
        let (_, losses) = united(rows.to_vec(), false);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert!(!loss.message.contains("folder"), "{}", loss.message);
        loss.message.clone()
    };
    let text = message(&paths.map(|path| at(path, path, false)));
    assert_eq!(
        text.matches("external document \"Source.f3d\" (").count(),
        2
    );
    assert!(text.contains(", external document \"Other.f3d\" (DR-4509)."));
    // A reference to a document that the decode also read.
    let path = paths[0];
    let text = message(&[at("reference", path, false), at("file", path, true)]);
    assert!(text.contains("links the document \"Source.f3d\" as"));
    assert!(text.contains(": external document \"Source.f3d\" (DR-4509)."));
}

#[test]
fn the_lineage_that_the_version_gives_is_annotated_as_derived() {
    let mut contexts = [40, 50].map(|record| context(record, &[]));
    contexts[1].source_version_urn = None;
    let mut ir = design(&contexts);
    let mut losses = Vec::new();
    let chosen = define(&service_decode_context(), &mut ir, &contexts, &mut losses).unwrap();
    assert!(chosen.is_empty());
    let row = &ir.model.product_definitions[0];
    let value = cadmpeg_core::serde_erase::json::to_value(row).unwrap();
    assert_eq!(
        value.pointer("/storage/document_id").unwrap(),
        "urn:adsk.wipprod:dm.lineage:SourceKey"
    );
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    super::super::exactness::annotate(&ir, &mut annotations, Vec::new(), &chosen).unwrap();
    let noted = annotations
        .exactness()
        .iter()
        .map(|(key, note)| (key.owner(), note.fields().clone()))
        .collect::<Vec<_>>();
    let [(id, fields)] = noted.as_slice() else {
        panic!("one note: {noted:?}");
    };
    assert_eq!(*id, row.id.as_str());
    assert_eq!(fields.get("storage.document_id"), Some(&Exactness::Derived));
}

/// A record without a version URN shares no definition with one of another name.
#[test]
fn a_name_that_the_records_of_one_version_do_not_share_is_annotated_as_inferred() {
    for (name, fields) in [
        (
            "Other v17",
            vec![
                ("label", Exactness::Inferred),
                ("storage.document_id", Exactness::Derived),
            ],
        ),
        (
            "Source v17",
            vec![("storage.document_id", Exactness::Derived)],
        ),
    ] {
        let mut contexts = [40, 50, 60].map(|record| context(record, &[]));
        contexts[1].source_name = name.to_owned();
        contexts[2].source_name = "Third v17".to_owned();
        contexts[2].source_version_urn = None;
        let mut ir = design(&contexts);
        let mut losses = Vec::new();
        let chosen = define(&service_decode_context(), &mut ir, &contexts, &mut losses).unwrap();
        let rows = &ir.model.product_definitions;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label.as_deref(), Some("Source v17"));
        let mut annotations = cadmpeg_ir::annotations::Annotations::default();
        super::super::exactness::annotate(&ir, &mut annotations, Vec::new(), &chosen).unwrap();
        let noted = annotations
            .exactness()
            .iter()
            .flat_map(|(key, note)| {
                let fields = note.fields().iter();
                fields.map(move |(field, exactness)| (key.owner(), field.as_str(), *exactness))
            })
            .collect::<Vec<_>>();
        let expected = fields
            .into_iter()
            .map(|(field, exactness)| (rows[0].id.as_str(), field, exactness))
            .collect::<Vec<_>>();
        assert_eq!(noted, expected, "{name}");
    }
}

/// The label, the document identity, the version, and the mark of the
/// definition of the source document of a record that stores `version`.
fn stated(version: Option<&str>) -> (Option<String>, [Option<String>; 2], Option<Unstated>) {
    let mut context = context(40, &[]);
    context.source_version_urn = version.map(str::to_owned);
    let definition = definition(&context);
    let Storage::External(document) = definition.storage else {
        panic!("the source document was not read");
    };
    assert!(document.path.is_none() && document.stamp.is_none() && document.object.is_none());
    assert_eq!(definition.source_name, None);
    (
        definition.label,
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
