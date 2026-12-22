// SPDX-License-Identifier: Apache-2.0
//! Tests of the v11 design of a Fusion document.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};

use crate::design::configurations::{Configuration, ParameterCell};
use crate::design::parameters::{Driven, Owner, Parameter, Value};
use crate::records::entity_header::{
    BaseTypeGuid, DesignFeatureTimeline, DesignTimelineFrame, SegmentType, SegmentTypeData,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use crate::records::identity::{Located, ReferenceRun};

mod history_states;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
const GROUND: &str = "21E03EC1-0E53-406D-A852-6D088D4D1E95";

fn timeline(stream: &str, source_ordinal: u32, items: &[u64]) -> DesignFeatureTimeline {
    let byte_offset = 100 * u64::from(source_ordinal);
    DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(stream, byte_offset),
        DesignTimelineFrame::test_items(
            byte_offset,
            items
                .iter()
                .map(|&value| Located { value, offset: 0 })
                .collect(),
        ),
        crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
        std::num::NonZeroU64::new(1).unwrap(),
        source_ordinal,
        std::num::NonZeroU64::new(1).unwrap(),
    )
    .unwrap()
}

fn record_type(guid: &str, entities: Vec<u64>) -> SegmentType {
    SegmentType::try_new(
        "f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#0".to_owned(),
        SegmentTypeData {
            byte_offset: 0,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 1,
            version_offset: 0,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(entities),
        },
    )
    .unwrap()
}

fn scope(stream: &str, kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#{record}"),
        kind,
        record,
    )
}

/// The documents that `scopes` and `timelines` state, with the losses charged.
fn documents(
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
    types: &[SegmentType],
) -> (
    BTreeMap<String, super::timeline::Projected>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut losses = Vec::new();
    let stored = crate::design::features::read(
        scopes,
        &crate::design::features::ordinals(scopes, timelines),
        &[],
        &mut Vec::new(),
    );
    let documents = crate::test_support::with_decode_context(|ctx| {
        super::timeline::project(ctx, &stored, scopes, timelines, types, &[], &mut losses)
    })
    .unwrap();
    (documents, losses)
}

fn members(container: &Container) -> &[Member] {
    let Container::Ordered { members, .. } = container else {
        panic!("ordered container")
    };
    members
}

fn tail_flags(suppression: [bool; 2], no_result: bool, rolled_back: bool) -> DesignScopeTailFlags {
    DesignScopeTailFlags {
        suppression,
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result,
        rolled_back,
        no_result_offset: 3,
        envelope_offset: None,
    }
}

/// The rollback marker, the members and the losses of one timeline of
/// `items`, whose scope tails carry the rolled-back flags in `flags`.
fn rollback_of(
    items: &[u64],
    flags: &[(u32, bool)],
) -> (
    Rollback,
    Vec<Member>,
    Vec<cadmpeg_ir::report::loss::LossKind>,
) {
    let scopes = flags
        .iter()
        .map(|&(record, rolled_back)| {
            let mut scope = scope(STREAM, DesignFeatureKind::Extrude, record);
            scope.tail_flags = Some(tail_flags([false; 2], false, rolled_back));
            scope
        })
        .collect::<Vec<_>>();
    let (mut documents, losses) = documents(&scopes, &[timeline(STREAM, 0, items)], &[]);
    let Container::Ordered {
        members, rollback, ..
    } = documents.remove("").unwrap().containers.remove(0)
    else {
        panic!("ordered container")
    };
    (
        rollback.expect("the flags state the rollback"),
        members,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

#[test]
fn a_referenced_design_is_a_document_of_its_own() {
    const XREF: &str = "role-1/reference-0/occurrence-0@";
    assert_eq!(crate::ids::document_prefix(STREAM), "");
    let nested = format!("f3d:{XREF}FusionAssetName[Active]/Design1/BulkStream.dat");
    assert_eq!(crate::ids::document_prefix(&nested), XREF);
    let deeper =
        "f3d:role-1/reference-0/occurrence-0/xref/role-2/reference-1/occurrence-3@Design1/BulkStream.dat";
    assert_eq!(
        crate::ids::document_prefix(deeper),
        "role-1/reference-0/occurrence-0/xref/role-2/reference-1/occurrence-3@"
    );
}

fn definition(id: &str, storage: Storage, bodies: &[&str]) -> ProductDefinition {
    let mut definition = ProductDefinition::root(
        ProductDefinitionId::mint(id).unwrap(),
        ExternalDocument::default(),
    );
    definition.storage = storage;
    definition.bodies = bodies
        .iter()
        .map(|body| BodyId::mint(*body).unwrap())
        .collect();
    definition
}

#[test]
fn a_definition_and_its_bodies_belong_to_the_scope_that_spans_it() {
    const XREF: &str = "role-1/reference-0/occurrence-0@";
    let root = crate::tree::file_root_id();
    let member = "f3d:xref:product-definition#role-1/reference-0/occurrence-0".to_owned();
    let definitions = [
        definition(
            root.as_str(),
            ProductDefinition::root(root.clone(), ExternalDocument::default()).storage,
            &["f3d:brep:entity#1"],
        ),
        definition(
            "f3d:model:component#a",
            Storage::Embedded,
            &["f3d:brep:entity#2"],
        ),
        definition(
            &member,
            file_definition(&member).storage,
            &["f3d:brep:entity#3"],
        ),
        definition(
            &format!("f3d:{XREF}model:component#b"),
            Storage::Embedded,
            &["f3d:brep:entity#4"],
        ),
        definition(
            "f3d:model:product-definition#external",
            Storage::External(ExternalDocument::default()),
            &[],
        ),
    ];
    assert_eq!(
        super::scope_definition(&definitions, XREF)
            .unwrap()
            .as_str(),
        member
    );
    let scopes = BTreeMap::from([
        (String::new(), (root, super::timeline::Projected::default())),
        (
            XREF.to_owned(),
            (
                ProductDefinitionId::mint(&member).unwrap(),
                super::timeline::Projected::default(),
            ),
        ),
    ]);
    let spans = validator_spans(
        &definitions,
        &scopes,
        &[(&member, &format!("f3d:{XREF}model:component#b"))],
    );
    let bodies = spans
        .into_iter()
        .map(|(prefix, span)| {
            (
                prefix,
                span.bodies
                    .iter()
                    .map(|body| body.as_str().to_owned())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        bodies,
        BTreeMap::from([
            (
                String::new(),
                vec![
                    "f3d:brep:entity#1".to_owned(),
                    "f3d:brep:entity#2".to_owned()
                ]
            ),
            (
                XREF.to_owned(),
                vec![
                    "f3d:brep:entity#3".to_owned(),
                    "f3d:brep:entity#4".to_owned()
                ]
            ),
        ])
    );
}

/// A scope over the file-stored definition `scope`, holding one feature per
/// `(key, owner)`, each naming its owner as its component.
fn component_document(
    scope: &str,
    definitions: Vec<ProductDefinition>,
    features: &[(&str, &str)],
) -> (
    cadmpeg_ir::CadIr,
    BTreeSet<FeatureId>,
    HashMap<FeatureId, ProductDefinitionId>,
) {
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions = definitions;
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope {
            definition: ProductDefinitionId::mint(scope).unwrap(),
            roots: vec![ContainerId::mint("f3d:design:container#timeline").unwrap()],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::default(),
            unstated: None,
        });
    let mut ids = BTreeSet::new();
    let mut owners = HashMap::new();
    let mut members = Vec::new();
    for (key, owner) in features {
        let id = FeatureId::mint(format!("f3d:design:feature#{key}")).unwrap();
        let owner = ProductDefinitionId::mint(*owner).unwrap();
        members.push(Member::Feature(id.clone()));
        ir.design.features.push(Feature {
            id: id.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: Some(owner.clone()),
            driven_by: None,
            native_ref: Some(
                cadmpeg_ir::ids::Identity::new(format!("{STREAM}:design-parameter-scope#{key}"))
                    .unwrap(),
            ),
            unstated: None,
        });
        ids.insert(id.clone());
        owners.insert(id, owner);
    }
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    (ir, ids, owners)
}

fn file_definition(id: &str) -> ProductDefinition {
    ProductDefinition::new(
        ProductDefinitionId::mint(id).unwrap(),
        Storage::File {
            document: ExternalDocument::path("part.f3d"),
            source: Some(cadmpeg_ir::SourceMeta::classified(
                cadmpeg_core::dialect::DialectLayers::of(
                    cadmpeg_core::dialect::DialectMatch::admitted(
                        cadmpeg_core::dialect::DialectId::parse("f3d:manifest-3-2-0-0").unwrap(),
                    ),
                ),
                BTreeMap::new(),
            )),
        },
    )
}

#[test]
fn member_stream_owners_are_withheld_and_root_stream_owners_are_retained() {
    let scope = "f3d:archive:product-definition#0";
    let owner = "f3d:member.f3d@model:component#child";
    let member_stream = "f3d:member.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";
    for (stream, owned) in [(member_stream, false), (STREAM, true)] {
        let occurrence = cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#child").unwrap();
        let mut root = file_definition(scope);
        root.occurrences.push(occurrence.clone());
        let (mut ir, ids, owners) = component_document(
            scope,
            vec![root, definition(owner, Storage::Embedded, &[])],
            &[("own", scope), ("child", owner)],
        );
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occurrence,
                ProductDefinitionId::mint(owner).unwrap(),
                None,
            ));
        for (index, feature) in ir.design.features.iter_mut().enumerate() {
            feature.native_ref = Some(
                cadmpeg_ir::ids::Identity::new(format!("{stream}:design-parameter-scope#{index}"))
                    .unwrap(),
            );
            if owned {
                feature.component = None;
            }
        }
        let mut losses = Vec::new();
        super::settle_components(
            &mut ir,
            &[(ProductDefinitionId::mint(scope).unwrap(), ids)],
            &owners,
            &BTreeSet::new(),
            &mut losses,
        );
        for (feature, expected) in ir.design.features.iter().zip([scope, owner]) {
            assert_eq!(
                feature.component.as_ref().map(ProductDefinitionId::as_str),
                owned.then_some(expected),
                "{stream}"
            );
        }
        if owned {
            assert!(losses.is_empty());
        } else {
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::HistoryMemberComponentUnstated.kind()
            );
            assert!(losses[0].message.contains(owner));
        }
    }
}

#[test]
fn projected_components_are_settled_before_operation_projection() {
    let scope = "f3d:archive:product-definition#0";
    let owner = "f3d:model:component#part";
    let (mut ir, _, owners) = component_document(
        scope,
        vec![
            file_definition(scope),
            definition(owner, Storage::Embedded, &[]),
        ],
        &[("feature", owner)],
    );
    let occurrence = cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#part").unwrap();
    ir.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            occurrence,
            ProductDefinitionId::mint(owner).unwrap(),
            None,
        ));
    let mut projected = crate::design_v11::timeline::Projected {
        features: std::mem::take(&mut ir.design.features),
        containers: std::mem::take(&mut ir.design.containers),
        ..Default::default()
    };
    for feature in &mut projected.features {
        feature.component = None;
    }
    ir.design.scopes.clear();
    let mut scopes = BTreeMap::from([(
        String::new(),
        (ProductDefinitionId::mint(scope).unwrap(), projected),
    )]);
    super::settle_projected_components(
        &mut ir,
        &mut scopes,
        &owners,
        &BTreeSet::new(),
        &mut Vec::new(),
    );
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(ir.design.containers.is_empty());
    assert_eq!(scopes[""].1.features.len(), 1);
    assert_eq!(scopes[""].1.containers.len(), 1);
    assert_eq!(
        scopes[""].1.features[0]
            .component
            .as_ref()
            .map(ProductDefinitionId::as_str),
        Some(owner)
    );
}

#[test]
fn a_feature_names_a_component_the_scope_reaches_through_an_occurrence() {
    const XREF: &str = "f3d:xref/role-1/reference-0/occurrence-0/";
    let scope = format!("{XREF}archive:product-definition#0");
    let placed = format!("{XREF}model:component#placed");
    let unplaced = format!("{XREF}model:component#unplaced");
    let mut member = file_definition(&scope);
    member.occurrences =
        vec![cadmpeg_ir::ids::OccurrenceId::mint(format!("{XREF}model:occurrence#0")).unwrap()];
    let (mut ir, ids, owners) = component_document(
        &scope,
        vec![
            member,
            definition(&placed, Storage::Embedded, &[]),
            definition(&unplaced, Storage::Embedded, &[]),
        ],
        &[("a", &scope), ("b", &placed), ("c", &unplaced)],
    );
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            cadmpeg_ir::ids::OccurrenceId::mint(format!("{XREF}model:occurrence#0")).unwrap(),
            ProductDefinitionId::mint(&placed).unwrap(),
            None,
        ));
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(&scope).unwrap(), ids)],
        &owners,
        &BTreeSet::new(),
        &mut Vec::new(),
    );
    let components = ir
        .design
        .features
        .iter()
        .map(|feature| feature.component.as_ref().map(ProductDefinitionId::as_str))
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [Some(scope.as_str()), Some(placed.as_str()), None]
    );
}

#[test]
fn uncertain_item_kinds_in_a_spanned_component_keep_none_with_one_loss() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let scope = "f3d:xref/role-1/reference-0/occurrence-0/archive:product-definition#0";
    let owner = "f3d:xref/role-1/reference-0/occurrence-0/model:component#embedded";
    let occurrence = cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#embedded").unwrap();
    let mut member = file_definition(scope);
    member.occurrences.push(occurrence.clone());
    let (mut ir, ids, owners) = component_document(
        scope,
        vec![member, definition(owner, Storage::Embedded, &[])],
        &[
            ("base", owner),
            ("cut", owner),
            ("insert", owner),
            ("extrude", owner),
        ],
    );
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            occurrence,
            ProductDefinitionId::mint(owner).unwrap(),
            None,
        ));
    let records = ["Base Feature", "CutPaste", "Component Insert", "Extrude"]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| {
            let id = format!("{STREAM}:design-parameter-scope#{}", 100 + index);
            ir.design.features[index].native_ref =
                Some(cadmpeg_ir::ids::Identity::new(id.clone()).unwrap());
            DesignParameterScope::empty(
                &id,
                DesignFeatureKind::try_from(kind.to_owned()).unwrap(),
                100 + u32::try_from(index).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let mut losses = Vec::new();
    let unstated = super::unstated_components(&records, &[], &ir.model.product_definitions);
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(scope).unwrap(), ids)],
        &owners,
        &unstated,
        &mut losses,
    );
    assert!(ir.design.features[..3]
        .iter()
        .all(|feature| feature.component.is_none()));
    assert_eq!(
        ir.design.features[3]
            .component
            .as_ref()
            .map(ProductDefinitionId::as_str),
        Some(owner)
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::HistoryMemberComponentUnstated.kind()
    );
    assert!(loss.message.contains(owner));
    for key in ["base", "cut", "insert"] {
        assert!(loss.message.contains(&format!("f3d:design:feature#{key}")));
    }
}

#[test]
fn a_base_feature_binding_only_bodies_of_its_owner_names_the_owner() {
    use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
    use crate::records::feature::base_feature::{
        DesignBaseFeatureConstruction, DesignBaseFeatureEntry,
    };
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let scope = "f3d:xref/role-1/reference-0/occurrence-0/archive:product-definition#0";
    let owner = "f3d:xref/role-1/reference-0/occurrence-0/model:component#embedded";
    let occurrence = cadmpeg_ir::ids::OccurrenceId::mint("f3d:model:occurrence#embedded").unwrap();
    let mut member = file_definition(scope);
    member.occurrences.push(occurrence.clone());
    let (mut ir, ids, owners) = component_document(
        scope,
        vec![
            member,
            definition(owner, Storage::Embedded, &["f3d:brep:entity#1"]),
        ],
        &[
            ("held", owner),
            ("foreign", owner),
            ("bodiless", owner),
            ("insert", owner),
        ],
    );
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            occurrence,
            ProductDefinitionId::mint(owner).unwrap(),
            None,
        ));
    let binding = |suffix: u64, body: &str| {
        DesignBodyBinding::try_from(DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            id: format!("{STREAM}:design-body-binding#{}", suffix * 100),
            stream: "FusionAssetName[Active]/Design1/BulkStream.dat".to_owned(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 7,
            asm_body_key_offset: suffix * 100,
            entity_suffix: suffix,
            entity_suffix_offset: suffix * 100 + 8,
            blob_name: "BREP.body".to_owned(),
            blob_name_offset: suffix * 100 + 20,
            body: Some(BodyId::mint(body).unwrap()),
        })
        .unwrap()
    };
    let bindings = [
        binding(20, "f3d:brep:entity#1"),
        binding(21, "f3d:brep:entity#2"),
    ];
    let records = [
        ("Base Feature", &[20][..]),
        ("Base Feature", &[21]),
        ("Base Feature", &[]),
        ("Component Insert", &[]),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (kind, suffixes))| {
        let id = format!("{STREAM}:design-parameter-scope#{}", 100 + index);
        ir.design.features[index].native_ref =
            Some(cadmpeg_ir::ids::Identity::new(id.clone()).unwrap());
        let mut record = DesignParameterScope::empty(
            &id,
            DesignFeatureKind::try_from(kind.to_owned()).unwrap(),
            100 + u32::try_from(index).unwrap(),
        );
        record.product_owner = Some(crate::records::feature::owner::DesignScopeOwner::Component(
            ProductDefinitionId::mint(owner).unwrap(),
        ));
        if let crate::records::feature::scope::DesignScopePayloadMut::BaseFeature(slot) =
            record.payload_mut()
        {
            let entry = |value: u64| DesignBaseFeatureEntry {
                value,
                offset: 0,
                field: [0; 6],
            };
            *slot = Some(DesignBaseFeatureConstruction::TimelineOwnedBodies {
                parameter_bodies: suffixes.iter().map(|suffix| entry(suffix + 100)).collect(),
                bodies: suffixes.iter().copied().map(entry).collect(),
                owner_record: 9,
                owner_reference_offset: 0,
                copy_sources: Vec::new(),
                owner_timeline_name: None,
            });
        }
        record
    })
    .collect::<Vec<_>>();
    let unstated = super::unstated_components(&records, &bindings, &ir.model.product_definitions);
    let mut losses = Vec::new();
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(scope).unwrap(), ids)],
        &owners,
        &unstated,
        &mut losses,
    );
    let components = ir
        .design
        .features
        .iter()
        .map(|feature| feature.component.as_ref().map(ProductDefinitionId::as_str))
        .collect::<Vec<_>>();
    assert_eq!(components, [Some(owner), None, None, None]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(!loss.message.contains("f3d:design:feature#held"));
    for key in ["foreign", "bodiless", "insert"] {
        assert!(loss.message.contains(&format!("f3d:design:feature#{key}")));
    }
}

#[test]
fn a_component_named_in_one_round_widens_the_span_of_the_next() {
    const XREF: &str = "f3d:xref/role-1/reference-0/occurrence-0/";
    let scope = format!("{XREF}archive:product-definition#0");
    let embedded = format!("{XREF}model:component#embedded");
    let child = format!("{XREF}archive:product-definition#1");
    let occurrence = |key: &str| {
        cadmpeg_ir::ids::OccurrenceId::mint(format!("{XREF}model:occurrence#{key}")).unwrap()
    };
    let mut member = file_definition(&scope);
    member.occurrences = vec![occurrence("embedded"), occurrence("child")];
    let (mut ir, ids, owners) = component_document(
        &scope,
        vec![
            member,
            definition(&embedded, Storage::Embedded, &[]),
            file_definition(&child),
        ],
        &[("a", &scope), ("b", &embedded), ("c", &child)],
    );
    for (key, prototype) in [("embedded", &embedded), ("child", &child)] {
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occurrence(key),
                ProductDefinitionId::mint(prototype).unwrap(),
                None,
            ));
    }
    for feature in &mut ir.design.features {
        feature.component = None;
    }
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(&scope).unwrap(), ids)],
        &owners,
        &BTreeSet::new(),
        &mut Vec::new(),
    );
    let components = ir
        .design
        .features
        .iter()
        .map(|feature| feature.component.as_ref().map(ProductDefinitionId::as_str))
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [
            Some(scope.as_str()),
            Some(embedded.as_str()),
            Some(child.as_str())
        ]
    );
}

#[test]
fn a_hosted_owner_outside_the_span_charges_one_loss_for_its_features() {
    const XREF: &str = "f3d:xref/role-1/reference-0/occurrence-0/";
    let scope = format!("{XREF}archive:product-definition#0");
    let unplaced = "f3d:hosted@model:component#unplaced".to_owned();
    let (mut ir, ids, owners) = component_document(
        &scope,
        vec![
            file_definition(&scope),
            definition(&unplaced, Storage::Embedded, &[]),
        ],
        &[("a", &scope), ("b", &unplaced), ("c", &unplaced)],
    );
    let mut losses = Vec::new();
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(&scope).unwrap(), ids)],
        &owners,
        &BTreeSet::new(),
        &mut losses,
    );
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.component.is_none()));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::HistoryMemberComponentUnstated.kind()
    );
    assert!(loss.message.contains(&unplaced));
    assert!(loss.message.contains("f3d:design:feature#b"));
    assert!(loss.message.contains("f3d:design:feature#c"));
}

#[test]
fn the_scope_owner_needs_no_component_loss() {
    let scope = "f3d:archive:product-definition#0";
    let (mut ir, ids, owners) = component_document(
        scope,
        vec![file_definition(scope)],
        &[("a", scope), ("b", scope)],
    );
    let mut losses = Vec::new();
    super::settle_components(
        &mut ir,
        &[(ProductDefinitionId::mint(scope).unwrap(), ids)],
        &owners,
        &BTreeSet::new(),
        &mut losses,
    );
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.component.is_none()));
    assert!(losses.is_empty());
}

#[test]
fn the_root_scope_is_the_root_component_where_its_record_stands_for_the_root() {
    let root = "f3d:model:component#root";
    let definitions = [
        definition(
            root,
            ProductDefinition::root(crate::tree::file_root_id(), ExternalDocument::default())
                .storage,
            &["f3d:brep:entity#1"],
        ),
        definition(
            "f3d:model:component#a",
            Storage::Embedded,
            &["f3d:brep:entity#2"],
        ),
    ];
    let scope = super::scope_definition(&definitions, "").unwrap();
    assert_eq!(scope.as_str(), root);
    let scopes = BTreeMap::from([(String::new(), (scope, ()))]);
    let span = validator_spans(&definitions, &scopes, &[])
        .remove("")
        .unwrap();
    assert_eq!(
        span.bodies.iter().map(BodyId::as_str).collect::<Vec<_>>(),
        ["f3d:brep:entity#1", "f3d:brep:entity#2"]
    );
    let stated = [definition(
        crate::tree::file_root_id().as_str(),
        ProductDefinition::root(crate::tree::file_root_id(), ExternalDocument::default()).storage,
        &[],
    )];
    assert_eq!(
        super::scope_definition(&stated, ""),
        Some(crate::tree::file_root_id())
    );
}

pub(super) fn parameter_id(key: &str) -> ParameterId {
    ParameterId::mint(format!("f3d:model:parameter#{key}")).unwrap()
}

/// A parameter that stores `value` in database units, or in no unit where
/// `unit` is empty.
pub(super) fn parameter(
    key: &str,
    owner: Option<&str>,
    expression: &str,
    unit: &str,
    value: f64,
) -> Parameter {
    Parameter {
        id: parameter_id(key),
        record: format!("{STREAM}:design-parameter#{key}"),
        owner: owner.map_or(Owner::Document, |owner| {
            Owner::Feature(FeatureId::mint(owner).unwrap())
        }),
        ordinal: 0,
        name: key.to_owned(),
        expression: expression.to_owned(),
        value: Value::Number {
            value: cadmpeg_ir::scalar::FiniteReal::new(value).unwrap(),
            unit: (!unit.is_empty()).then(|| unit.to_owned()),
        },
        display: None,
        dependencies: Vec::new(),
        role: None,
        hole: None,
        comment: None,
        driven: None,
    }
}

fn number(value: f64, unit: Option<cadmpeg_ir::design::units::UnitSymbol>) -> Expression {
    use cadmpeg_ir::design::units::{Unit, UnitFactor};
    Expression::Neutral(Neutral(Node::Number {
        value: cadmpeg_ir::scalar::NonNegativeReal::new(value).unwrap(),
        unit: Unit(
            unit.into_iter()
                .map(|symbol| UnitFactor {
                    symbol,
                    power: std::num::NonZeroI8::new(1).unwrap(),
                })
                .collect(),
        ),
    }))
}

#[test]
fn parameters_keep_declared_units_and_stored_values() {
    use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;
    let legacy = [
        parameter("inch", None, "1 in", "in", 2.54),
        parameter("area", None, "2 mm^2", "mm^2", 0.02),
        parameter("mass", None, "3 kg", "kg", 3.0),
        parameter("unknown", None, "4 custom", "custom", 4.0),
    ];
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut Vec::new(),
    );
    assert_eq!(
        projected[0].unit.as_ref().unwrap().0[0].symbol,
        UnitSymbol::In
    );
    assert_eq!(
        projected[0].value,
        Some(ParameterValue::Number(FiniteReal::new(25.4).unwrap()))
    );
    assert_eq!(projected[1].kind, Some(ValueKind::Quantity(Quantity::AREA)));
    assert!(matches!(
        &projected[1].definition,
        ParameterDefinition::Expression(Expression::Neutral(_))
    ));
    assert_eq!(
        projected[1].value,
        Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap()))
    );
    assert_eq!(
        projected[2].kind,
        Some(ValueKind::Quantity(Quantity::of(0, 1, 0, 0)))
    );
    assert!(matches!(
        &projected[2].definition,
        ParameterDefinition::Expression(Expression::Neutral(_))
    ));
    assert_eq!(
        projected[2].value,
        Some(ParameterValue::Number(FiniteReal::new(3.0).unwrap()))
    );
    assert!(matches!(projected[3].kind, Some(ValueKind::Native(_))));
    assert_eq!(
        projected[3].value,
        Some(ParameterValue::Number(FiniteReal::new(4.0).unwrap()))
    );
    assert_eq!(projected[3].unit, None);
}

/// Fusion states a unitless parameter's unit as "No Units". It is a dimensionless real, so an
/// expression that reads it is a neutral tree that type-checks, not source text.
#[test]
fn a_parameter_in_no_units_is_a_dimensionless_real_other_expressions_can_read() {
    use cadmpeg_ir::design::parameter::ParameterDefinition;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    let legacy = [
        parameter("steps", None, "4", "No Units", 4.0),
        Parameter {
            dependencies: vec![parameter_id("steps")],
            ..parameter("twice", None, "steps * 2", "", 8.0)
        },
    ];
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut Vec::new(),
    );
    assert_eq!(projected[0].kind, Some(ValueKind::Quantity(Quantity::REAL)));
    assert_eq!(projected[0].unit, None);
    assert_eq!(
        projected[0].value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(4.0).unwrap()
        ))
    );
    assert!(matches!(
        &projected[1].definition,
        ParameterDefinition::Expression(Expression::Neutral(_))
    ));
}

fn source(tokens: Vec<ExpressionToken<ParameterRef>>) -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens,
        unplaced: Vec::new(),
    }
}

#[test]
fn parameters_state_literals_and_source_text_in_their_scope() {
    use cadmpeg_ir::scalar::FiniteReal;
    const OWNER: &str = "f3d:model:feature#extrude:20";
    const XREF: &str = "role-1/reference-0/occurrence-0@";
    let mut shared = parameter("shared", None, "2 mm", "mm", 0.2);
    shared.record =
        format!("f3d:{XREF}FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter#shared");
    let legacy = [
        Parameter {
            role: Some("Linear Dimension-1".to_owned()),
            comment: Some("depth".to_owned()),
            ..parameter("d1", Some(OWNER), "10 mm", "mm", 1.0)
        },
        Parameter {
            dependencies: vec![parameter_id("d1")],
            ..parameter("d2", Some(OWNER), "d1 * 2", "mm", 2.0)
        },
        parameter("turn", None, "45 deg", "deg", std::f64::consts::FRAC_PI_4),
        Parameter {
            dependencies: vec![parameter_id("d1")],
            ..parameter("alias", None, "d1", "mm", 1.0)
        },
        parameter("count", None, "3", "", 3.0),
        parameter("bare", None, "3", "mm", 0.3),
        Parameter {
            owner: Owner::Unresolved(77),
            ..parameter("lost", None, "1 mm", "mm", 0.1)
        },
        shared,
        parameter(
            "other",
            Some("f3d:model:feature#other:9"),
            "1 mm",
            "mm",
            0.1,
        ),
    ];
    let root = crate::tree::file_root_id();
    let referenced =
        ProductDefinitionId::mint("f3d:xref:product-definition#role-1/reference-0/occurrence-0")
            .unwrap();
    let scopes = BTreeMap::from([
        (String::new(), root.clone()),
        (XREF.to_owned(), referenced.clone()),
    ]);
    let features = BTreeSet::from([OWNER]);
    let mut losses = Vec::new();
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &scopes,
        &BTreeSet::new(),
        &features,
        &mut losses,
    );
    let [outside, unresolved] = losses.as_slice() else {
        panic!("two losses: {losses:?}")
    };
    assert_eq!(
        outside.code,
        crate::loss::F3dLossCode::ParameterOwnerOutsideTimeline.kind()
    );
    assert!(
        outside.message.ends_with(legacy[8].id.as_str()),
        "{}",
        outside.message
    );
    assert_eq!(
        unresolved.code,
        crate::loss::F3dLossCode::ParameterOwnerUnresolvedOmitted.kind()
    );
    assert!(
        unresolved.message.ends_with(legacy[6].id.as_str()),
        "{}",
        unresolved.message
    );
    let by_name = projected
        .iter()
        .map(|parameter| (parameter.name.as_ref().unwrap().as_str(), parameter))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        by_name.keys().copied().collect::<Vec<_>>(),
        ["alias", "bare", "count", "d1", "d2", "shared", "turn"]
    );
    assert_eq!(by_name["shared"].owner, None);
    assert_eq!(by_name["shared"].scope, referenced);
    let d1 = by_name["d1"];
    assert_eq!(d1.scope, root);
    assert_eq!(
        d1.owner,
        Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
            FeatureId::mint(OWNER).unwrap()
        ))
    );
    assert_eq!(
        d1.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            FiniteReal::new(10.0).unwrap()
        ))
    );
    assert_eq!(d1.comment.as_deref(), Some("depth"));
    assert_eq!(
        d1.source_settings,
        BTreeMap::from([(
            cadmpeg_ir::codec_name!("f3d:role"),
            cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                cadmpeg_core::nonblank_literal!("Linear Dimension-1")
            )),
        )])
    );
    let definition = |name: &str| {
        let cadmpeg_ir::design::parameter::ParameterDefinition::Expression(expression) =
            &by_name[name].definition
        else {
            panic!("expression")
        };
        expression.clone()
    };
    assert_eq!(definition("d1"), number(10.0, Some(UnitSymbol::Mm)));
    assert_eq!(
        definition("d2"),
        Expression::Neutral(Neutral(
            cadmpeg_ir::design::expr::parse(
                "$0 * 2",
                &[ParameterRef {
                    target: RefTarget::Parameter(by_name["d1"].id.clone()),
                    through: None,
                }],
                &[],
            )
            .unwrap()
        ))
    );
    assert_eq!(
        definition("alias"),
        Expression::Neutral(Neutral(Node::Reference(ParameterRef {
            target: RefTarget::Parameter(by_name["d1"].id.clone()),
            through: None,
        })))
    );
    assert_eq!(by_name["turn"].owner, None);
    assert_eq!(definition("turn"), number(45.0, Some(UnitSymbol::Deg)));
    assert_eq!(definition("count"), number(3.0, None));
    assert_eq!(
        definition("bare"),
        source(vec![ExpressionToken::Text("3".to_owned())])
    );
}

/// The parameter of a driven (reference) dimension is `Driven` (§5.12, D11).
/// Its value is the measured value its frame stores, not the value of the
/// literal its record stores, and the source setting `f3d:literal` keeps
/// that literal; with no measured value it has no value. A driving dimension's
/// parameter keeps its literal expression.
#[test]
fn the_parameter_of_a_driven_dimension_is_driven() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
    use cadmpeg_ir::scalar::FiniteReal;
    const OWNER: &str = "f3d:model:feature#sketch:20";
    let legacy = [
        Parameter {
            role: Some("Linear Dimension-2".to_owned()),
            driven: Some(Driven {
                measured: Some(12.25),
            }),
            ..parameter("reference", Some(OWNER), "12.5 mm", "mm", 1.25)
        },
        Parameter {
            role: Some("Linear Dimension-4".to_owned()),
            driven: Some(Driven { measured: None }),
            ..parameter("unmeasured", Some(OWNER), "3 mm", "mm", 0.3)
        },
        Parameter {
            role: Some("Linear Dimension-3".to_owned()),
            ..parameter("driving", Some(OWNER), "4 mm", "mm", 0.4)
        },
    ];
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let mut losses = Vec::new();
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER]),
        &mut losses,
    );
    assert!(losses.is_empty(), "{losses:?}");
    let [reference, unmeasured, driving] = projected.as_slice() else {
        panic!("three parameters: {projected:?}")
    };
    let literal = |text: &str| {
        Some(NativeOption::Text(Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new(text.to_owned()).unwrap(),
        )))
    };
    assert!(matches!(reference.definition, ParameterDefinition::Driven));
    assert_eq!(
        reference.value,
        Some(ParameterValue::Number(FiniteReal::new(12.25).unwrap()))
    );
    assert_eq!(
        reference
            .source_settings
            .get(super::parameters::LITERAL)
            .cloned(),
        literal("12.5 mm")
    );
    assert!(matches!(unmeasured.definition, ParameterDefinition::Driven));
    assert_eq!(unmeasured.value, None);
    assert_eq!(
        unmeasured
            .source_settings
            .get(super::parameters::LITERAL)
            .cloned(),
        literal("3 mm")
    );
    assert!(matches!(
        &driving.definition,
        ParameterDefinition::Expression(expression)
            if expression == &number(4.0, Some(UnitSymbol::Mm))
    ));
    assert_eq!(
        driving.value,
        Some(ParameterValue::Number(FiniteReal::new(4.0).unwrap()))
    );
    assert_eq!(
        driving.source_settings.get(super::parameters::LITERAL),
        None
    );
    assert!(reference.native_options.is_empty());
}

#[test]
fn a_hosted_referenced_designs_user_parameters_stay_off_the_scope_that_hosts_it() {
    const FIRST: &str = "role-1/reference-0/occurrence-0@";
    const SECOND: &str = "role-1/reference-1/occurrence-0@";
    const UNLISTED: &str = "role-1/reference-2/occurrence-0@";
    const OWNER: &str = "f3d:role-1/reference-0/occurrence-0@model:feature#extrude:5";
    let in_document = |prefix: &str, key: &str, name: &str, owner: Option<&str>| {
        let mut parameter = parameter(key, owner, "4 mm", "mm", 0.4);
        parameter.name = name.to_owned();
        parameter.record = format!(
            "f3d:{prefix}FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter#{key}"
        );
        parameter
    };
    let legacy = [
        in_document(FIRST, "first_width", "width", None),
        in_document(SECOND, "second_width", "width", None),
        in_document(UNLISTED, "unlisted_height", "height", None),
        in_document(FIRST, "depth", "depth", Some(OWNER)),
        parameter("length", None, "8 mm", "mm", 0.8),
    ];
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([
        (String::new(), root.clone()),
        (FIRST.to_owned(), root.clone()),
        (SECOND.to_owned(), root.clone()),
    ]);
    let hosted = BTreeSet::from([FIRST.to_owned(), SECOND.to_owned()]);
    let mut losses = Vec::new();
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &scopes,
        &hosted,
        &BTreeSet::from([OWNER]),
        &mut losses,
    );
    let stated = projected
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.scope.clone(),
                parameter.owner.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stated,
        [
            (
                "depth",
                root.clone(),
                Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    FeatureId::mint(OWNER).unwrap()
                ))
            ),
            ("length", root, None),
        ]
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::ParameterReferencedDesignUnscoped.kind()
    );
    let named = loss.message.split_whitespace().collect::<BTreeSet<_>>();
    for unscoped in &legacy[..3] {
        assert!(named.contains(unscoped.id.as_str()), "{}", loss.message);
    }
}

#[test]
fn each_class_of_parameter_the_design_omits_charges_one_loss_naming_them() {
    use crate::loss::F3dLossCode;
    const OWNER: &str = "f3d:model:feature#extrude:20";
    const OUTSIDE: &str = "f3d:model:feature#unlisted:9";
    let mut blank = parameter("blank", None, "1 mm", "mm", 0.1);
    blank.name = "  ".to_owned();
    let mut loose = parameter("loose", None, "1 mm", "mm", 0.1);
    loose.record = "loose".to_owned();
    let legacy = [
        parameter("kept", Some(OWNER), "1 mm", "mm", 0.1),
        parameter("first", Some(OUTSIDE), "1 mm", "mm", 0.1),
        parameter("second", Some(OUTSIDE), "1 mm", "mm", 0.1),
        Parameter {
            owner: Owner::Unresolved(77),
            ..parameter("unowned", None, "1 mm", "mm", 0.1)
        },
        loose,
        blank,
    ];
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let mut losses = Vec::new();
    let projected = super::parameters::project(
        &legacy,
        &HashMap::new(),
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER]),
        &mut losses,
    );
    let [kept] = projected.as_slice() else {
        panic!("one parameter: {projected:?}")
    };
    assert_eq!(kept.id, legacy[0].id);
    let expected = [
        (F3dLossCode::ParameterOwnerOutsideTimeline, &legacy[1..3]),
        (F3dLossCode::ParameterOwnerUnresolvedOmitted, &legacy[3..4]),
        (
            F3dLossCode::ParameterReferencedDesignUnscoped,
            &legacy[4..5],
        ),
        (F3dLossCode::ParameterNameBlank, &legacy[5..6]),
    ];
    assert_eq!(losses.len(), expected.len(), "{losses:?}");
    for (loss, (code, omitted)) in losses.iter().zip(expected) {
        assert_eq!(loss.code, code.kind());
        let words = loss.message.split_whitespace().collect::<Vec<_>>();
        assert_eq!(words[0], omitted.len().to_string(), "{}", loss.message);
        for parameter in omitted {
            assert!(words.contains(&parameter.id.as_str()), "{}", loss.message);
        }
    }
}

/// The row `key` of the configuration table of the document with `prefix`.
fn configuration(
    prefix: &str,
    key: &str,
    active: bool,
    properties: &[(&str, &str)],
) -> Configuration {
    Configuration {
        id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
            "f3d:{prefix}configuration:variant#{key}"
        ))
        .unwrap(),
        document: format!("f3d:{prefix}configuration:entry#table"),
        ordinal: 0,
        active,
        name: Some(key.to_owned()),
        properties: properties
            .iter()
            .map(|(key, value)| {
                (
                    cadmpeg_core::text::NonBlankString::new((*key).to_owned()).unwrap(),
                    (*value).to_owned(),
                )
            })
            .collect(),
        parameters: BTreeMap::new(),
        features: BTreeMap::new(),
    }
}

#[test]
fn the_active_row_is_the_base_and_other_rows_state_their_cells() {
    use crate::design::configurations::CellValue;
    const OWNER: &str = "f3d:model:feature#extrude:20";
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let features = BTreeSet::from([OWNER]);
    let parameters = super::parameters::project(
        &[parameter("d1", Some(OWNER), "10 mm", "mm", 1.0)],
        &HashMap::new(),
        &scopes,
        &BTreeSet::new(),
        &features,
        &mut Vec::new(),
    );
    let d1 = parameters[0].id.clone();
    let row = |key: &str, active: bool| Configuration {
        parameters: BTreeMap::from([(
            d1.clone(),
            ParameterCell {
                expression: "12 mm".to_owned(),
                value: Some(CellValue::Length(
                    cadmpeg_ir::scalar::Length::new(12.0).unwrap(),
                )),
            },
        )]),
        features: BTreeMap::from([(FeatureId::mint(OWNER).unwrap(), false)]),
        ..configuration("", key, active, &[])
    };
    let mut losses = Vec::new();
    let projected = super::configurations::project(
        &[
            row("wide", true),
            Configuration {
                ordinal: 1,
                ..row("narrow", false)
            },
        ],
        &scopes,
        &BTreeSet::new(),
        &features,
        &parameters,
        &[],
        &mut losses,
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        projected.active[&root].as_str(),
        "f3d:configuration:variant#wide"
    );
    let [wide, narrow] = projected.records.as_slice() else {
        panic!("two configurations")
    };
    assert!(wide.name.as_ref().is_some_and(|name| name == "wide"));
    assert_eq!((wide.position, narrow.position), (Some(0), Some(1)));
    assert_eq!(
        wide.overrides,
        cadmpeg_ir::design::configuration::Overrides::default()
    );
    assert_eq!(narrow.scope, root);
    let parameter = &narrow.overrides.parameters[&d1];
    assert_eq!(
        parameter.expression,
        Some(number(12.0, Some(UnitSymbol::Mm)))
    );
    assert_eq!(
        parameter.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(12.0).unwrap()
        ))
    );
    assert_eq!(
        narrow.overrides.features[&FeatureId::mint(OWNER).unwrap()].suppressed,
        Some(true)
    );
}

#[test]
fn rows_and_cells_the_design_omits_are_named_by_one_loss_per_class() {
    use crate::loss::F3dLossCode;
    use cadmpeg_ir::design::ids::ParameterId;
    const OWNER: &str = "f3d:model:feature#extrude:20";
    const UNLISTED: &str = "f3d:model:feature#unlisted:9";
    const HOSTED: &str = "role-1/reference-0/occurrence-0@";
    const UNKEYED: &str = "role-1/reference-1/occurrence-0@";
    const INACTIVE: &str = "role-1/reference-2/occurrence-0@";
    let root = crate::tree::file_root_id();
    let inactive_scope =
        ProductDefinitionId::mint("f3d:xref:product-definition#role-1/reference-2/occurrence-0")
            .unwrap();
    let scopes = BTreeMap::from([
        (String::new(), root.clone()),
        (HOSTED.to_owned(), root.clone()),
        (INACTIVE.to_owned(), inactive_scope),
    ]);
    let hosted = BTreeSet::from([HOSTED.to_owned()]);
    let features = BTreeSet::from([OWNER]);
    let parameters = super::parameters::project(
        &[parameter("d1", Some(OWNER), "10 mm", "mm", 0.1)],
        &HashMap::new(),
        &scopes,
        &hosted,
        &features,
        &mut Vec::new(),
    );
    let d1 = parameters[0].id.clone();
    let ghost = ParameterId::mint("f3d:model:parameter#ghost").unwrap();
    let cell = |expression: &str| ParameterCell {
        expression: expression.to_owned(),
        value: None,
    };
    let row = |prefix: &str, key: &str, active: bool| Configuration {
        parameters: BTreeMap::from([(d1.clone(), cell("12 mm")), (ghost.clone(), cell("3 mm"))]),
        features: [OWNER, UNLISTED]
            .map(|id| (FeatureId::mint(id).unwrap(), false))
            .into(),
        ..configuration(prefix, key, active, &[])
    };
    let legacy = [
        row("", "base", true),
        row("", "variant", false),
        row(HOSTED, "hosted_base", true),
        row(HOSTED, "hosted_variant", false),
        row(UNKEYED, "unkeyed", true),
        row(INACTIVE, "orphan", false),
    ];
    let mut losses = Vec::new();
    let projected = super::configurations::project(
        &legacy,
        &scopes,
        &hosted,
        &features,
        &parameters,
        &[],
        &mut losses,
    );
    assert_eq!(
        projected.active,
        BTreeMap::from([(root, legacy[0].id.clone())])
    );
    let [base, variant] = projected.records.as_slice() else {
        panic!("two configurations: {:?}", projected.records)
    };
    assert_eq!((&base.id, &variant.id), (&legacy[0].id, &legacy[1].id));
    assert_eq!(
        variant.overrides.parameters.keys().collect::<Vec<_>>(),
        [&d1]
    );
    assert_eq!(
        variant.overrides.features.keys().collect::<Vec<_>>(),
        [&FeatureId::mint(OWNER).unwrap()]
    );
    let [unscoped, inactive, unstated, uncached] = losses.as_slice() else {
        panic!("four losses: {losses:?}")
    };
    assert_eq!(
        unscoped.code,
        F3dLossCode::ConfigurationReferencedDesignUnscoped.kind()
    );
    let named = unscoped.message.split_whitespace().collect::<Vec<_>>();
    assert_eq!(named[0], "3", "{}", unscoped.message);
    for row in &legacy[2..5] {
        assert!(named.contains(&row.id.as_str()), "{}", unscoped.message);
    }
    assert_eq!(
        inactive.code,
        F3dLossCode::ConfigurationScopeWithoutActiveRow.kind()
    );
    assert!(
        inactive.message.ends_with(legacy[5].id.as_str()),
        "{}",
        inactive.message
    );
    assert_eq!(
        unstated.code,
        F3dLossCode::ConfigurationOverrideUnstated.kind()
    );
    assert!(unstated.message.starts_with("2 "), "{}", unstated.message);
    for cell in [ghost.as_str(), UNLISTED] {
        assert!(
            unstated
                .message
                .contains(&format!("{cell} in {}", legacy[1].id)),
            "{}",
            unstated.message
        );
    }
    assert_eq!(variant.overrides.parameters[&d1].value, None);
    assert_eq!(
        uncached.code,
        F3dLossCode::ConfigurationOverrideValueUnprojected.kind()
    );
    assert!(
        uncached
            .message
            .ends_with(&format!(": {d1} in {}", legacy[1].id)),
        "{}",
        uncached.message
    );
}

#[test]
fn configuration_properties_are_named_by_a_loss() {
    use crate::loss::F3dLossCode;
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root)]);
    let row = |key: &str, active: bool, properties: &[(&str, &str)]| {
        configuration("", key, active, properties)
    };
    let legacy = [
        row("wide", true, &[("property:Part Number", "W-1")]),
        row(
            "narrow",
            false,
            &[
                ("property:Part Number", "N-1"),
                ("suppressed:column-3", "true"),
                ("parameter:column-4", "4 mm"),
            ],
        ),
        row("plain", false, &[]),
    ];
    let mut losses = Vec::new();
    let projected = super::configurations::project(
        &legacy,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[],
        &mut losses,
    );
    assert_eq!(projected.records.len(), 3);
    let [unstated, properties] = losses.as_slice() else {
        panic!("two losses: {losses:?}")
    };
    assert_eq!(
        unstated.code,
        F3dLossCode::ConfigurationOverrideUnstated.kind()
    );
    assert!(unstated.message.starts_with("2 "), "{}", unstated.message);
    for key in ["suppressed:column-3", "parameter:column-4"] {
        assert!(
            unstated
                .message
                .contains(&format!("{key} in {}", legacy[1].id)),
            "{}",
            unstated.message
        );
    }
    assert_eq!(
        properties.code,
        F3dLossCode::ConfigurationPropertyUnprojected.kind()
    );
    assert!(
        properties
            .message
            .ends_with(&format!(": property:Part Number in {}", legacy[0].id)),
        "{}",
        properties.message
    );
    assert_eq!(
        projected.records[1].overrides.definitions[&crate::tree::file_root_id()].part_number,
        Some(cadmpeg_ir::design::configuration::PartNumber::Text(
            "N-1".to_owned()
        ))
    );
}

#[test]
fn part_number_and_description_cells_of_other_rows_override_the_scope_definition() {
    use crate::loss::F3dLossCode;
    use cadmpeg_ir::design::configuration::{DefinitionOverride, PartNumber};
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let row = |key: &str, active: bool, properties: &[(&str, &str)]| {
        configuration("", key, active, properties)
    };
    let legacy = [
        row(
            "base",
            true,
            &[
                ("property:Part Number", "B-1"),
                ("property:Description", "Base"),
            ],
        ),
        row(
            "typed",
            false,
            &[
                ("property:Part Number", "W-1"),
                ("property:Description", "Wide plate"),
                ("property:Finish", "Anodized"),
            ],
        ),
        row(
            "blank",
            false,
            &[("property:Part Number", ""), ("property:Description", "")],
        ),
    ];
    let mut losses = Vec::new();
    let projected = super::configurations::project(
        &legacy,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[],
        &mut losses,
    );
    let [base, typed, blank] = projected.records.as_slice() else {
        panic!("three configurations: {:?}", projected.records)
    };
    assert!(base.overrides.definitions.is_empty());
    assert_eq!(
        typed.overrides.definitions,
        BTreeMap::from([(
            root.clone(),
            DefinitionOverride {
                description: Some("Wide plate".to_owned()),
                part_number: Some(PartNumber::Text("W-1".to_owned())),
                ..DefinitionOverride::default()
            }
        )])
    );
    assert_eq!(
        blank.overrides.definitions,
        BTreeMap::from([(
            root,
            DefinitionOverride {
                description: Some(String::new()),
                part_number: Some(PartNumber::ConfigurationName),
                ..DefinitionOverride::default()
            }
        )])
    );
    let [properties, assumed] = losses.as_slice() else {
        panic!("two losses: {losses:?}")
    };
    assert_eq!(
        assumed.code,
        F3dLossCode::ConfigurationPartNumberNameAssumed.kind()
    );
    assert_eq!(
        properties.code,
        F3dLossCode::ConfigurationPropertyUnprojected.kind()
    );
    assert!(
        properties.message.starts_with("3 "),
        "{}",
        properties.message
    );
    for named in [
        format!("property:Part Number in {}", legacy[0].id),
        format!("property:Description in {}", legacy[0].id),
        format!("property:Finish in {}", legacy[1].id),
    ] {
        assert!(
            properties.message.contains(&named),
            "{}",
            properties.message
        );
    }
}

/// The configuration properties that the projection of one active row with
/// `cells` names, where the scope's definition states `part_number` and
/// `description`.
fn unprojected_active_cells(
    cells: &[(&str, &str)],
    part_number: Option<&str>,
    description: Option<&str>,
) -> Vec<String> {
    use crate::loss::F3dLossCode;
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let mut definition =
        ProductDefinition::root(root, cadmpeg_ir::products::ExternalDocument::default());
    definition.part_number = part_number.map(str::to_owned);
    definition.description = description.map(str::to_owned);
    let row = configuration("", "wide", true, cells);
    let id = row.id.clone();
    let mut losses = Vec::new();
    let projected = super::configurations::project(
        &[row],
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[
            ProductDefinition::new(
                crate::ids::archive_product_definition_id(),
                cadmpeg_ir::products::Storage::Embedded,
            ),
            definition,
        ],
        &mut losses,
    );
    assert_eq!(
        projected.records[0].overrides,
        cadmpeg_ir::design::configuration::Overrides::default()
    );
    losses
        .iter()
        .flat_map(|loss| {
            assert_eq!(
                loss.code,
                F3dLossCode::ConfigurationPropertyUnprojected.kind()
            );
            let (_, named) = loss.message.split_once(": ").unwrap();
            named
                .split("; ")
                .map(|cell| cell.strip_suffix(&format!(" in {id}")).unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn an_active_part_number_cell_is_stated_by_a_definition_that_agrees() {
    let cells = |text| [("property:Part Number", text)];
    let unprojected = |text, stored| unprojected_active_cells(&cells(text), stored, None);
    assert!(unprojected("W-1", Some("W-1")).is_empty());
    assert!(unprojected("", Some("wide")).is_empty());
    for (text, stored) in [
        ("W-1", Some("W-2")),
        ("W-1", Some("wide")),
        ("W-1", None),
        ("", Some("W-1")),
        ("", None),
    ] {
        assert_eq!(
            unprojected(text, stored),
            ["property:Part Number"],
            "{text:?} against {stored:?}"
        );
    }
}

#[test]
fn an_active_description_cell_is_stated_by_a_definition_that_agrees() {
    let cells = |text| [("property:Description", text)];
    let unprojected = |text, stored| unprojected_active_cells(&cells(text), Some("W-1"), stored);
    assert!(unprojected("Base", Some("Base")).is_empty());
    assert!(unprojected("", None).is_empty());
    assert_eq!(
        unprojected_active_cells(&cells(""), None, None),
        ["property:Description"],
        "an empty cell against a definition with no stored property"
    );
    for (text, stored) in [("Base", Some("Other")), ("Base", None), ("", Some("Other"))] {
        assert_eq!(
            unprojected(text, stored),
            ["property:Description"],
            "{text:?} against {stored:?}"
        );
    }
}

#[test]
fn an_empty_part_number_cell_of_another_row_is_named_as_an_assumption() {
    use crate::loss::F3dLossCode;
    let root = crate::tree::file_root_id();
    let scopes = BTreeMap::from([(String::new(), root.clone())]);
    let mut definition =
        ProductDefinition::root(root, cadmpeg_ir::products::ExternalDocument::default());
    definition.part_number = Some("wide".to_owned());
    let rows = [
        configuration("", "wide", true, &[("property:Part Number", "")]),
        configuration("", "typed", false, &[("property:Part Number", "N-1")]),
        configuration("", "blank", false, &[("property:Part Number", "")]),
    ];
    let mut losses = Vec::new();
    super::configurations::project(
        &rows,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &[],
        &[definition],
        &mut losses,
    );
    let [assumed] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        assumed.code,
        F3dLossCode::ConfigurationPartNumberNameAssumed.kind()
    );
    assert!(
        assumed.message.starts_with("1 ")
            && assumed.message.ends_with(&format!(": {}", rows[2].id)),
        "{}",
        assumed.message
    );
}

#[test]
fn another_property_of_the_active_row_is_named_by_the_loss() {
    assert_eq!(
        unprojected_active_cells(
            &[("property:Finish", "W-1"), ("property:Part Number", "W-1")],
            Some("W-1"),
            Some("W-1"),
        ),
        ["property:Finish"]
    );
}

/// A feature's parameter takes the local ordinal of its owner record, where
/// the feature's owner records state distinct ordinals of one parameter
/// scope.
#[test]
fn an_owned_parameter_is_placed_by_its_owner_record() {
    use super::parameters::OwnerPlace;
    const OWNER: &str = "f3d:model:feature#extrude:20";
    const SHARED: &str = "f3d:model:feature#fillet:30";
    let legacy = [
        parameter("d1", Some(OWNER), "10 mm", "mm", 0.1),
        parameter("d2", Some(OWNER), "20 mm", "mm", 0.1),
        parameter("r1", Some(SHARED), "1 mm", "mm", 0.1),
        parameter("r2", Some(SHARED), "2 mm", "mm", 0.1),
    ];
    let place = |key: &str, ordinal: u32| {
        (
            format!("{STREAM}:design-parameter#{key}"),
            OwnerPlace {
                list: (STREAM.to_owned(), 7),
                ordinal,
                owner_index: ordinal,
                evaluated: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
            },
        )
    };
    let places = HashMap::from([
        place("d1", 1),
        place("d2", 0),
        place("r1", 0),
        place("r2", 0),
    ]);
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let projected = super::parameters::project(
        &legacy,
        &places,
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER, SHARED]),
        &mut Vec::new(),
    );
    let positions = projected
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.position,
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        positions,
        BTreeMap::from([("d1", Some(1)), ("d2", Some(0)), ("r1", None), ("r2", None)])
    );
}

mod definition_incomplete;
mod member_component;
mod parameter_display;
mod parameter_only;
mod timeline_items;
mod timeline_match;

fn validator_spans<T>(
    definitions: &[ProductDefinition],
    scopes: &BTreeMap<String, (ProductDefinitionId, T)>,
    edges: &[(&str, &str)],
) -> BTreeMap<String, super::Span> {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions = definitions.to_vec();
    for (index, (owner, prototype)) in edges.iter().enumerate() {
        let id =
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{index}")).unwrap();
        ir.model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.id.as_str() == *owner)
            .unwrap()
            .occurrences
            .push(id.clone());
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                id,
                ProductDefinitionId::mint(*prototype).unwrap(),
                None,
            ));
    }
    for (definition, _) in scopes.values() {
        let (document, _, _) = component_document(definition.as_str(), Vec::new(), &[]);
        let mut scope = document.design.scopes.into_iter().next().unwrap();
        scope.roots.clear();
        ir.design.scopes.push(scope);
    }
    let expected = ir.spanned_definitions_of_scopes();
    let spans = super::span(&ir.model.product_definitions, &expected, scopes);
    for (prefix, (definition, _)) in scopes {
        assert_eq!(
            spans[prefix]
                .definitions
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect::<BTreeSet<_>>(),
            expected[definition.as_str()]
        );
    }
    spans
}

#[test]
fn embedded_root_scope_spans_only_placed_components() {
    let root = "f3d:model:component#root";
    let child = "f3d:model:component#child";
    let detached = "f3d:model:component#detached";
    let definitions = [
        definition(root, Storage::Embedded, &["f3d:brep:entity#1"]),
        definition(child, Storage::Embedded, &["f3d:brep:entity#2"]),
        definition(detached, Storage::Embedded, &["f3d:brep:entity#3"]),
    ];
    let scopes = BTreeMap::from([(
        String::new(),
        (ProductDefinitionId::mint(root).unwrap(), ()),
    )]);
    let span = validator_spans(&definitions, &scopes, &[(root, child)])
        .remove("")
        .unwrap();
    assert_eq!(
        span.definitions,
        BTreeSet::from([
            ProductDefinitionId::mint(root).unwrap(),
            ProductDefinitionId::mint(child).unwrap(),
        ])
    );
    assert_eq!(
        span.bodies,
        BTreeSet::from([
            BodyId::mint("f3d:brep:entity#1").unwrap(),
            BodyId::mint("f3d:brep:entity#2").unwrap(),
        ])
    );
}

#[test]
fn linked_design_bodies_follow_the_settled_host_scope_span() {
    let root = "f3d:model:component#root";
    let child = "f3d:model:component#child";
    let linked = "f3d:xref:product-definition#linked.f3d";
    let (mut ir, _, owners) = component_document(
        root,
        vec![
            definition(root, Storage::Embedded, &["f3d:brep:entity#1"]),
            definition(child, Storage::Embedded, &[]),
            definition(
                linked,
                file_definition(linked).storage,
                &["f3d:linked.f3d@brep:entity#2"],
            ),
            definition(
                "f3d:model:component#detached",
                Storage::Embedded,
                &["f3d:brep:entity#3"],
            ),
        ],
        &[("child", child)],
    );
    for (index, prototype) in [child, linked].into_iter().enumerate() {
        let occurrence =
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{index}")).unwrap();
        ir.model.product_definitions[0]
            .occurrences
            .push(occurrence.clone());
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                occurrence,
                ProductDefinitionId::mint(prototype).unwrap(),
                None,
            ));
    }
    let projected = super::timeline::Projected {
        features: std::mem::take(&mut ir.design.features),
        containers: std::mem::take(&mut ir.design.containers),
        ..Default::default()
    };
    ir.design.scopes.clear();
    let mut scopes = BTreeMap::from([(
        String::new(),
        (ProductDefinitionId::mint(root).unwrap(), projected),
    )]);
    let mut losses = Vec::new();
    let spanned = super::settle_projected_components(
        &mut ir,
        &mut scopes,
        &owners,
        &BTreeSet::new(),
        &mut losses,
    );
    let span = super::span(&ir.model.product_definitions, &spanned, &scopes)
        .remove("")
        .unwrap();
    assert_eq!(
        span.definitions,
        [root, child, linked]
            .into_iter()
            .map(|id| ProductDefinitionId::mint(id).unwrap())
            .collect()
    );
    assert_eq!(
        span.bodies,
        ["f3d:brep:entity#1", "f3d:linked.f3d@brep:entity#2"]
            .into_iter()
            .map(|id| BodyId::mint(id).unwrap())
            .collect()
    );
    assert!(losses.is_empty());
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(ir.design.containers.is_empty());
}

mod rollback;
