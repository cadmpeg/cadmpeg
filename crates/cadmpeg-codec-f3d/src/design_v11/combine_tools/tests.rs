// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use crate::records::feature::combine::BooleanKind;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    DefinitionRef, OccurrencePath, PathStep, PickContext, Picked, Picks, StepRef,
};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::test_support::synthetic_feature_timelines;
use crate::loss::F3dLossCode;
use crate::records::bodies::{BodyVisibility, BodyVisibilityWire};
use crate::records::feature::combine::{
    DesignCombineBodySelection, DesignCombineExternalBodyIdentity,
    DesignCombineExternalBodyIdentityWire, DesignCombineForm,
    DesignCombineLegacyExternalBodyIdentity, DesignCombineOperation, DesignCombineTools,
};
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::xref::{XrefPlacementSource, XrefReference};

const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#10";
const MEMBER_SCOPE: &str =
    "f3d:role-r/reference-0/occurrence-0@Design/BulkStream.dat:design-parameter-scope#10";
const OCCURRENCE: &str = "f3d:model:occurrence#xref-0-0";
const REFERENCE: &str = "f3d:xref:reference#0-occurrence-0";
const MEMBER: &str = "f3d:xref:product-definition#role-r/reference-0/occurrence-0";
const MEMBER_BODY: &str = "f3d:role-r/reference-0/occurrence-0@brep:entity#1";
const OTHER_BODY: &str = "f3d:role-r/reference-0/occurrence-0@brep:entity#2";
/// The source occurrence identity that the legacy placement fixture stores.
const SOURCE_OCCURRENCE: u64 = 0x0102_0304_0506_0708;
const BROWSER_NODE: u64 = 303;
/// The second occurrence of the member, its reference, and the source
/// occurrence identity that its placement stores.
const OTHER_OCCURRENCE: &str = "f3d:model:occurrence#xref-0-1";
const OTHER_REFERENCE: &str = "f3d:xref:reference#0-occurrence-1";
const OTHER_SOURCE_OCCURRENCE: u64 = SOURCE_OCCURRENCE + 16;

/// One tool selector: the source occurrence, browser node, and occurrence
/// reference it stores.
type Tool = (u64, u64, u64);

const TOOL: Tool = (SOURCE_OCCURRENCE, BROWSER_NODE, 500);

fn identity(
    (source_occurrence_identity, browser_node_entity, occurrence_reference): Tool,
) -> DesignCombineLegacyExternalBodyIdentity {
    DesignCombineLegacyExternalBodyIdentity {
        selector_asset_id: "11111111-1111-4111-8111-111111111111"
            .to_owned()
            .try_into()
            .expect("GUID"),
        selector_asset_id_offset: 44,
        selector_context_id: "22222222-2222-4222-8222-222222222222"
            .to_owned()
            .try_into()
            .expect("GUID"),
        selector_context_id_offset: 120,
        occurrence_reference,
        occurrence_reference_offset: 205,
        browser_node_entity,
        browser_node_entity_offset: 220,
        source_occurrence_identity,
        source_occurrence_identity_offset: 229,
        tail_values: [0, 0],
        tail_value_offsets: [285, 297],
    }
}

fn modern_identity() -> DesignCombineExternalBodyIdentity {
    DesignCombineExternalBodyIdentityWire {
        selector_asset_id: "11111111-1111-4111-8111-111111111111"
            .to_owned()
            .try_into()
            .expect("GUID"),
        selector_asset_id_offset: 44,
        selector_context_id: "22222222-2222-4222-8222-222222222222"
            .to_owned()
            .try_into()
            .expect("GUID"),
        selector_context_id_offset: 120,
        occurrence_reference: 500,
        occurrence_reference_offset: 205,
        external_body_reference: 700,
        external_body_reference_offset: 220,
        external_segment: 2,
        external_segment_offset: 229,
        external_asset_id: "11111111-1111-4111-8111-111111111111"
            .to_owned()
            .try_into()
            .expect("GUID"),
        external_asset_id_offset: 237,
        external_link_name: "component-body-link".into(),
        external_link_name_offset: 314,
        external_property_key: None,
        external_property_key_offset: None,
        external_version_urn: None,
        external_version_urn_offset: None,
        tail_values: [0, 0],
        tail_value_offsets: [359, 371],
    }
    .try_into()
    .unwrap()
}

/// A Combine whose tools store the legacy selectors `tools`; `None` is a tool
/// of the same design.
fn scope(tools: &[Option<Tool>]) -> DesignParameterScope {
    let selection = |(index, tool): (usize, &Option<Tool>)| DesignCombineBodySelection {
        record_index: 12 + u32::try_from(index).unwrap(),
        external_identity: None,
        legacy_external_identity: tool.map(identity),
        body_node: None,
    };
    let mut selections = tools.iter().enumerate().map(selection);
    let first = selections.next().unwrap();
    let mut scope = DesignParameterScope::empty(SCOPE, DesignFeatureKind::Combine, 10);
    if let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() {
        slot.operation = Some(DesignCombineOperation {
            form: DesignCombineForm::ExtendedReference,
            operation: BooleanKind::Join,
            operation_offset: 0,
            keep_tools: false,
            keep_tools_offset: 0,
            target_record_index: 11,
            target_body_node: None,
            tools: DesignCombineTools {
                first,
                additional: selections.collect(),
            },
            destination: crate::records::feature::combine::DesignCombineDestination::default(),
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });
    }
    scope
}

fn visibility(body: &str, selector: u64, browser_node_entity: u64) -> BodyVisibility {
    BodyVisibility::try_from(BodyVisibilityWire {
        id: format!(
            "f3d:role-r/reference-0/occurrence-0@Breps/BREP.synthetic.smbh:body-visibility#{selector}"
        ),
        body: BodyId::mint(body).unwrap(),
        stream: "Design/BulkStream.dat".into(),
        byte_offset: 10,
        asm_body_key_offset: 20,
        asm_body_key: selector,
        entity_suffix: 297,
        browser_node_entity,
        visible: true,
        display: None,
    })
    .unwrap()
}

/// The occurrence placement record that stores [`SOURCE_OCCURRENCE`].
fn placement() -> Vec<u8> {
    crate::test_support::legacy_attributed_external_placement(
        crate::test_support::assembly_fixture::XREF_ROLE,
        false,
        None,
    )
}

/// `frame` with [`OTHER_SOURCE_OCCURRENCE`] in place of [`SOURCE_OCCURRENCE`].
fn other(frame: &[u8]) -> Vec<u8> {
    let stored = SOURCE_OCCURRENCE.to_le_bytes();
    let mut frame = frame.to_vec();
    for offset in 0..frame.len() - 8 {
        if frame[offset..].starts_with(&stored) {
            frame[offset..offset + 8].copy_from_slice(&OTHER_SOURCE_OCCURRENCE.to_le_bytes());
        }
    }
    frame
}

/// The reference `ordinal` that `frame` places.
fn reference(id: &str, ordinal: u32, frame: Vec<u8>) -> XrefReference {
    XrefReference {
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        hidden_contained: Vec::new(),
        id: id.into(),
        ordinal: 0,
        occurrence_ordinal: ordinal,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: frame.into(),
            occurrence_guid: None,
            stream: "f3d:Design/BulkStream.dat".into(),
            carrier_record_index: 10,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: crate::test_support::assembly_fixture::XREF_ROLE
            .to_owned()
            .try_into()
            .unwrap(),
        neutron_data: String::new(),
        transform: None,
    }
}

/// An archive whose root document holds the Combine of `tools` and two
/// occurrences, placed by `frame` and its [`other`], of a member whose bodies
/// have `visibilities`. The member is a design scope where `timeline` is set.
fn archive(
    frame: Vec<u8>,
    tools: &[Option<Tool>],
    visibilities: &[BodyVisibility],
    timeline: bool,
) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut root =
        ProductDefinition::root(crate::tree::file_root_id(), ExternalDocument::default());
    root.occurrences = [OCCURRENCE, OTHER_OCCURRENCE]
        .map(|id| OccurrenceId::mint(id).unwrap())
        .into();
    let member = ProductDefinitionId::mint(MEMBER).unwrap();
    let mut definition = ProductDefinition::new(
        member.clone(),
        Storage::File {
            document: ExternalDocument::default(),
            source: Some(cadmpeg_ir::SourceMeta::classified(
                cadmpeg_core::dialect::DialectLayers::of(
                    cadmpeg_core::dialect::DialectMatch::admitted(
                        cadmpeg_core::dialect::DialectId::parse("f3d:manifest-3-2-0-0").unwrap(),
                    ),
                ),
                BTreeMap::new(),
            )),
        },
    );
    definition.bodies = [MEMBER_BODY, OTHER_BODY]
        .map(|body| BodyId::mint(body).unwrap())
        .into();
    ir.model.product_definitions = vec![root, definition];
    for (id, reference) in [(OCCURRENCE, REFERENCE), (OTHER_OCCURRENCE, OTHER_REFERENCE)] {
        let mut occurrence = Occurrence::new(OccurrenceId::mint(id).unwrap(), member.clone(), None);
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(reference.to_owned());
        ir.model.occurrences.push(occurrence);
    }
    let references = [
        reference(OTHER_REFERENCE, 1, other(&frame)),
        reference(REFERENCE, 0, frame),
    ];
    let mut scopes = vec![scope(tools)];
    if timeline {
        scopes.push(DesignParameterScope::empty(
            MEMBER_SCOPE,
            DesignFeatureKind::Extrude,
            10,
        ));
    }
    let timelines = synthetic_feature_timelines(&scopes);
    crate::test_support::with_decode_context(|ctx| {
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(ctx, "design_parameter_scopes", &scopes)
            .unwrap();
        namespace
            .set_arena(ctx, "design_feature_timelines", &timelines)
            .unwrap();
        namespace
            .set_arena(ctx, "xref_references", &references)
            .unwrap();
        namespace
            .set_arena(ctx, "body_visibilities", visibilities)
            .unwrap();
    });
    ir
}

/// The tool picks of the one Combine of the design of `ir`, and the losses of
/// the tools.
fn projected(mut ir: cadmpeg_ir::CadIr) -> (Vec<Picked>, Vec<LossNote>) {
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            DecodeDepth::Design,
            &HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    losses.retain(|loss| {
        [
            F3dLossCode::FeatureCombineToolExternalBodyUnbound.kind(),
            F3dLossCode::FeatureCombineToolExternalFinalStateAssumed.kind(),
        ]
        .contains(&loss.code)
    });
    let combines = ir
        .design
        .features
        .into_iter()
        .filter_map(|feature| match feature.definition.operation {
            FeatureOperation::Combine(combine) => Some(combine.tools),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [tools] = <[_; 1]>::try_from(combines).unwrap();
    let Picks::Named(members) = tools.picks else {
        panic!("named tools");
    };
    (members.as_slice().to_vec(), losses)
}

/// The path that steps once, to `occurrence`.
fn path(occurrence: &str) -> OccurrencePath {
    OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(OccurrenceId::mint(occurrence).unwrap()),
        configuration: None,
    }])
}

/// Assert that `pick` names the final state of `body` through `occurrence`.
fn assert_binds(pick: &Picked, occurrence: &str, body: &str) {
    assert_eq!(
        pick.context,
        Some(PickContext::Occurrence(path(occurrence)))
    );
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(BodyId::mint(body).unwrap())])
    );
    assert!(pick.native.is_some());
}

fn assert_charges(losses: &[LossNote], code: F3dLossCode) {
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&code.kind()],
        "{losses:#?}"
    );
}

#[test]
fn a_legacy_tool_names_the_inserted_design_body_through_its_occurrence() {
    for frame in [
        placement(),
        crate::test_support::legacy_occurrence_record(
            crate::test_support::assembly_fixture::XREF_ROLE,
            10,
            None,
        ),
    ] {
        let ir = archive(
            frame,
            &[Some(TOOL)],
            &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
            true,
        );
        let (picks, losses) = projected(ir);
        let [pick] = picks.as_slice() else {
            panic!("one tool: {picks:#?}");
        };
        assert_binds(pick, OCCURRENCE, MEMBER_BODY);
        assert_charges(
            &losses,
            F3dLossCode::FeatureCombineToolExternalFinalStateAssumed,
        );
    }
}

#[test]
fn legacy_tools_name_distinct_bodies_in_tool_order() {
    let ir = archive(
        placement(),
        &[
            Some((SOURCE_OCCURRENCE, BROWSER_NODE + 1, 500)),
            Some((SOURCE_OCCURRENCE, BROWSER_NODE, 501)),
        ],
        &[
            visibility(MEMBER_BODY, 0, BROWSER_NODE),
            visibility(OTHER_BODY, 1, BROWSER_NODE + 1),
        ],
        true,
    );
    let (picks, losses) = projected(ir);
    let [first, second] = picks.as_slice() else {
        panic!("two tools: {picks:#?}");
    };
    assert_binds(first, OCCURRENCE, OTHER_BODY);
    assert_binds(second, OCCURRENCE, MEMBER_BODY);
    assert_charges(
        &losses,
        F3dLossCode::FeatureCombineToolExternalFinalStateAssumed,
    );
}

/// The tools of one Combine can name bodies of different occurrences.
#[test]
fn legacy_tools_name_one_body_of_two_occurrences() {
    let ir = archive(
        placement(),
        &[
            Some(TOOL),
            Some((OTHER_SOURCE_OCCURRENCE, BROWSER_NODE, 501)),
        ],
        &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
        true,
    );
    let (picks, losses) = projected(ir);
    let [first, second] = picks.as_slice() else {
        panic!("two tools: {picks:#?}");
    };
    assert_binds(first, OCCURRENCE, MEMBER_BODY);
    assert_binds(second, OTHER_OCCURRENCE, MEMBER_BODY);
    assert_charges(
        &losses,
        F3dLossCode::FeatureCombineToolExternalFinalStateAssumed,
    );
}

#[test]
fn a_legacy_tool_without_a_unique_join_states_no_body_and_charges_a_loss() {
    let member = || visibility(MEMBER_BODY, 0, BROWSER_NODE);
    for (tools, visibilities) in [
        (
            vec![Some((SOURCE_OCCURRENCE + 1, BROWSER_NODE, 500))],
            vec![member()],
        ),
        (
            vec![Some(TOOL)],
            vec![member(), visibility(OTHER_BODY, 1, BROWSER_NODE)],
        ),
        (vec![Some(TOOL)], Vec::new()),
        (
            vec![Some(TOOL)],
            vec![visibility("f3d:brep:entity#9", 0, BROWSER_NODE)],
        ),
        (
            vec![Some(TOOL), Some((SOURCE_OCCURRENCE, BROWSER_NODE, 501))],
            vec![member()],
        ),
    ] {
        let ir = archive(placement(), &tools, &visibilities, true);
        let (picks, losses) = projected(ir);
        assert_eq!(picks.len(), tools.len());
        for pick in &picks {
            assert!(
                pick.context.is_none() && pick.resolved.is_none(),
                "{pick:#?}"
            );
            assert!(pick.native.is_some());
        }
        assert_charges(&losses, F3dLossCode::FeatureCombineToolExternalBodyUnbound);
    }
}

/// A member that is no design scope has no current state: the pick names the
/// occurrence, and the missing body is charged.
#[test]
fn a_legacy_tool_of_a_member_without_a_design_scope_names_the_occurrence_alone() {
    let ir = archive(
        placement(),
        &[Some(TOOL)],
        &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
        false,
    );
    let (picks, losses) = projected(ir);
    let [pick] = picks.as_slice() else {
        panic!("one tool: {picks:#?}");
    };
    assert_eq!(
        pick.context,
        Some(PickContext::Occurrence(path(OCCURRENCE)))
    );
    assert!(pick.resolved.is_none());
    assert_charges(&losses, F3dLossCode::FeatureCombineToolExternalBodyUnbound);
}

/// A legacy selector beside a tool of the same design, and two selectors of
/// one identity, name no bodies: an archive and a document on its own charge
/// them once.
#[test]
fn mixed_and_repeated_legacy_tools_are_charged_once() {
    for tools in [[Some(TOOL), None], [Some(TOOL), Some(TOOL)]] {
        let ir = archive(
            placement(),
            &tools,
            &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
            true,
        );
        let (picks, losses) = projected(ir);
        assert!(picks.iter().all(|pick| pick.context.is_none()));
        assert_charges(&losses, F3dLossCode::FeatureCombineToolExternalBodyUnbound);

        let alone = super::super::body::tests::Document::new([scope(&tools)]).stated();
        assert_eq!(
            alone
                .losses
                .iter()
                .filter(
                    |loss| loss.code == F3dLossCode::FeatureCombineToolExternalBodyUnbound.kind()
                )
                .count(),
            1
        );
        assert!(alone.noted(F3dLossCode::FeatureDesignOperandNative));
    }
}

/// A Combine of an embedded component names the body of a design inserted
/// beside that component in the assembly of its scope.
#[test]
fn a_legacy_tool_beside_the_component_of_the_combine_is_named_in_context() {
    const COMPONENT_OCCURRENCE: &str = "f3d:model:occurrence#component";
    let component = ProductDefinitionId::mint("f3d:model:component#1").unwrap();
    let mut ir = archive(
        placement(),
        &[Some(TOOL)],
        &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
        true,
    );
    let occurrence = OccurrenceId::mint(COMPONENT_OCCURRENCE).unwrap();
    ir.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    ir.model
        .product_definitions
        .push(ProductDefinition::new(component.clone(), Storage::Embedded));
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence, component.clone(), None));
    let mut host = scope(&[Some(TOOL)]);
    host.product_owner = Some(DesignScopeOwner::Component(component));
    let member = DesignParameterScope::empty(MEMBER_SCOPE, DesignFeatureKind::Extrude, 10);
    crate::test_support::with_decode_context(|ctx| {
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameter_scopes", &[host, member])
            .unwrap();
    });
    let (picks, losses) = projected(ir);
    let [pick] = picks.as_slice() else {
        panic!("one tool: {picks:#?}");
    };
    assert_eq!(
        pick.context,
        Some(PickContext::InContext {
            assembly: DefinitionRef {
                definition: crate::tree::file_root_id(),
                configuration: None,
            },
            own: Some(path(COMPONENT_OCCURRENCE)),
            target: Some(path(OCCURRENCE)),
        })
    );
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(BodyId::mint(MEMBER_BODY).unwrap())])
    );
    assert_charges(
        &losses,
        F3dLossCode::FeatureCombineToolExternalFinalStateAssumed,
    );
}

/// No record of an archive joins the modern selector of a tool to a body.
#[test]
fn a_modern_cross_document_tool_states_no_body_and_charges_a_loss() {
    let mut ir = archive(
        placement(),
        &[Some(TOOL)],
        &[visibility(MEMBER_BODY, 0, BROWSER_NODE)],
        true,
    );
    let mut host = scope(&[Some(TOOL)]);
    if let DesignScopePayloadMut::Combine(slot) = host.payload_mut() {
        let tool = &mut slot.operation.as_mut().unwrap().tools.first;
        tool.legacy_external_identity = None;
        tool.external_identity = Some(modern_identity());
    }
    let member = DesignParameterScope::empty(MEMBER_SCOPE, DesignFeatureKind::Extrude, 10);
    crate::test_support::with_decode_context(|ctx| {
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(ctx, "design_parameter_scopes", &[host, member])
            .unwrap();
    });
    let (picks, losses) = projected(ir);
    assert!(picks.iter().all(|pick| pick.context.is_none()));
    assert_charges(&losses, F3dLossCode::FeatureCombineToolExternalBodyUnbound);
}

#[test]
fn a_combine_without_cross_document_selectors_charges_no_tool_loss() {
    let ir = archive(placement(), &[None], &[], true);
    let (picks, losses) = projected(ir);
    assert!(picks.iter().all(|pick| pick.context.is_none()));
    assert!(losses.is_empty(), "{losses:#?}");
}
