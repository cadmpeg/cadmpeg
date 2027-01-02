// SPDX-License-Identifier: Apache-2.0

use super::{bind_combine_tools, tool_occurrence_losses, ComponentSources};
use crate::history::recipe_chains::tests as recipe_chains;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use cadmpeg_f3d_native::records::feature::combine::{
    BooleanKind, DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination,
    DesignCombineForm, DesignCombineOperation, DesignCombineTools,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::{RecordedValue, ReferenceRun};
use cadmpeg_f3d_native::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector, DesignComponentBodyContext, DesignComponentNamingSpace,
};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyLink, DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignComponentBody,
    DesignOperandOwner,
};
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CONTEXTS: [&str; 2] = [
    "11111111-1111-1111-1111-111111111111",
    "22222222-2222-2222-2222-222222222222",
];
const TARGET: u32 = 101;
const TOOL: u32 = 201;

type Links<'a> = &'a [(i64, &'a str, i64)];

fn history(source: &str, states: &[(i64, Links<'_>)]) -> AsmHistory {
    crate::test_support::history::history(
        format!("f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-history#0"),
        0,
        None,
        false,
        states
            .iter()
            .enumerate()
            .map(|(position, &(state_id, links))| {
                (
                    AsmDeltaState {
                        id: format!(
                            "f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-delta-state#{state_id}"
                        ),
                        parent: "history".into(),
                        byte_offset: 0,
                        state_id,
                        version_flag: 1,
                        state_flag: 0,
                        previous_ref: None,
                        next_ref: states.get(position + 1).map(|&(state_id, _)| state_id),
                        node_index: state_id,
                        partner_ref: None,
                        owner_ref: 0,
                        bulletin_boards: Vec::new(),
                        records: Vec::new(),
                        transition: None,
                    },
                    Some(AsmHistoricalTopology {
                        bodies: links.iter().map(|&(body, _, _)| body).collect(),
                        body_design_links: links
                            .iter()
                            .map(|&(body, design_id, design_reference)| {
                                AsmHistoricalBodyDesignLink {
                                    body,
                                    design_id: design_id.into(),
                                    design_reference,
                                    length_assumed: false,
                                    earlier: Vec::new(),
                                }
                            })
                            .collect(),
                        ..AsmHistoricalTopology::default()
                    }),
                    Vec::new(),
                )
            })
            .collect(),
    )
}

fn operand(record: u32, ordinal: u32, context: &str, slot: i64) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: ordinal,
        },
        class_tag: "365".to_owned().try_into().unwrap(),
        context_id: context.to_owned().try_into().unwrap(),
        references: vec![crate::design::test_support::body_recipe_reference(1092, 33)],
        recipe_id: format!("recipe-{record}"),
        resolved_body_state_id: Some(1),
        resolved_body_slot: Some(slot),
        resolved_body_face_slots: vec![10],
        next_byte_offset: 256,
        ..crate::design::test_support::body_recipe_operand_draft(STREAM, 100, record)
    })
    .unwrap()
}

fn recipe(record: u32, design_id: &str, selector: u32) -> ConstructionRecipe {
    ConstructionRecipe {
        id: format!("recipe-{record}"),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Body,
        design: Some(ConstructionRecipeDesign {
            id: RecordedValue {
                value: design_id.into(),
                offset: 0,
            },
            selector: Some(ConstructionRecipeSelector {
                value: selector,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    }
}

fn sources(naming_spaces: &[DesignComponentNamingSpace]) -> ComponentSources<'_> {
    ComponentSources {
        naming_spaces,
        bindings: &[],
    }
}

fn combine() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::Combine,
        100,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("Combine payload");
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::Standard,
        operation: BooleanKind::Join,
        operation_offset: 8,
        keep_tools: false,
        keep_tools_offset: 12,
        destination: DesignCombineDestination::TargetComponent,
        target_record_index: TARGET,
        target_body_node: None,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: TOOL,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    scope
}

fn naming_space(record: u64, context: &str, blobs: &[&str]) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record + 1,
        context_uuid: format!("{record:08}-3333-3333-3333-333333333333")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(DesignComponentBodyContext {
            definition_record_index: record,
            uuid: context.to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: blobs
                .iter()
                .map(|blob| format!("BREP.{blob}.smbh"))
                .collect(),
        }),
    }
}

fn bound(
    context: &str,
    slot: i64,
    selector: u32,
    component_links: Links<'_>,
    naming_spaces: &[DesignComponentNamingSpace],
) -> [DesignBodyRecipeOperand; 2] {
    charged(context, slot, selector, component_links, naming_spaces).0
}

fn charged(
    context: &str,
    slot: i64,
    selector: u32,
    component_links: Links<'_>,
    naming_spaces: &[DesignComponentNamingSpace],
) -> ([DesignBodyRecipeOperand; 2], Vec<(usize, LossNote)>) {
    let histories = [
        history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
        history("b", &[(7, component_links), (6, component_links)]),
    ];
    let mut operands = [
        operand(TARGET, 1, CONTEXTS[0], 1),
        operand(TOOL, 3, context, slot),
    ];
    let mut losses = vec![
        (0, F3dLossCode::BodyLinkLengthAssumed.note("target")),
        (1, F3dLossCode::BodyLinkLengthAssumed.note("tool")),
    ];
    bind_combine_tools(
        &mut operands,
        &[recipe(TARGET, "301", 7), recipe(TOOL, "1092", selector)],
        &[combine()],
        sources(naming_spaces),
        &histories,
        &mut losses,
    );
    (operands, losses)
}

/// A further operand with the recipe of the tool, which reads its body in `state`
/// or took it from the tool.
#[test]
fn an_operand_that_took_its_body_from_a_tool_of_another_component_loses_it() {
    for (state, context, kept) in [
        (None, CONTEXTS[1], false),
        (Some(1), CONTEXTS[1], true),
        (None, CONTEXTS[0], true),
    ] {
        let mut copy = operand(301, 1, context, 1);
        copy.recipe_id = format!("recipe-{TOOL}");
        copy.resolved_body_state_id = state;
        if state.is_none() {
            copy.resolved_body_face_slots.clear();
        }
        let mut operands = [
            operand(TARGET, 1, CONTEXTS[0], 1),
            operand(TOOL, 3, CONTEXTS[1], 1),
            copy,
        ];
        let links: Links<'_> = &[(5, "1092", 7)];
        let mut losses = vec![(
            2,
            F3dLossCode::HistoricalBodyRecipeHistoryInferred.note("copy"),
        )];
        bind_combine_tools(
            &mut operands,
            &[recipe(TARGET, "301", 7), recipe(TOOL, "1092", 7)],
            &[combine()],
            sources(&components()),
            &[
                history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
                history("b", &[(7, links), (6, links)]),
            ],
            &mut losses,
        );
        let [_, tool, copy] = operands;
        assert!(tool.component_body.is_some());
        assert_eq!(
            copy.resolved_body_slot,
            kept.then_some(1),
            "{state:?} {context}"
        );
        assert_eq!(losses.len(), usize::from(kept), "{state:?} {context}");
    }
}

/// One operand reads its body in a state of its own, so the copy can come from it.
#[test]
fn a_copy_stays_beside_an_operand_that_reads_its_body_in_a_state() {
    let with_tool_recipe = |record, state| {
        let mut operand = operand(record, 1, CONTEXTS[1], 1);
        operand.recipe_id = format!("recipe-{TOOL}");
        operand.resolved_body_state_id = state;
        operand
    };
    let mut operands = [
        operand(TARGET, 1, CONTEXTS[0], 1),
        operand(TOOL, 3, CONTEXTS[1], 1),
        with_tool_recipe(301, None),
        with_tool_recipe(401, Some(1)),
    ];
    let links: Links<'_> = &[(5, "1092", 7)];
    bind_combine_tools(
        &mut operands,
        &[recipe(TARGET, "301", 7), recipe(TOOL, "1092", 7)],
        &[combine()],
        sources(&components()),
        &[
            history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
            history("b", &[(7, links), (6, links)]),
        ],
        &mut Vec::new(),
    );
    let [_, tool, copy, stated] = operands;
    assert!(tool.component_body.is_some());
    assert_eq!(copy.resolved_body_slot, Some(1));
    assert_eq!(stated.resolved_body_slot, Some(1));
}

fn components() -> [DesignComponentNamingSpace; 2] {
    [
        naming_space(10, CONTEXTS[0], &["a"]),
        naming_space(30, CONTEXTS[1], &["b"]),
    ]
}

#[test]
fn a_tool_of_another_component_selects_the_body_whose_last_link_its_recipe_stores() {
    let [target, tool] = bound(
        CONTEXTS[1],
        1,
        7,
        &[(5, "1092", 7), (6, "1092", 8)],
        &components(),
    );
    assert_eq!(target.resolved_body_slot, Some(1));
    assert_eq!(target.component_body, None);
    assert_eq!(tool.resolved_body_slot, None);
    assert_eq!(tool.resolved_body_state_id, None);
    assert!(tool.resolved_body_face_slots.is_empty());
    assert_eq!(
        tool.component_body,
        Some(DesignComponentBody {
            brep_source: "b.smbh".into(),
            slot: 5,
            named_by_node: false,
            named_by_chain: false,
        })
    );
}

#[test]
fn a_tool_of_another_component_without_one_linked_body_selects_no_body() {
    for (selector, links) in [
        (7, &[(5, "1092", 7), (6, "1092", 7)][..]),
        (9, &[(5, "1092", 7), (6, "1092", 8)][..]),
        (7, &[(5, "109", 7)][..]),
    ] {
        for slot in [1, 4] {
            let [_, tool] = bound(CONTEXTS[1], slot, selector, links, &components());
            assert_eq!(tool.resolved_body_slot, None);
            assert_eq!(tool.component_body, None);
        }
    }
}

fn in_part(id: &str) -> String {
    cadmpeg_f3d_native::ids::qualify(id, "part").expect("a scoped identity")
}

fn bound_in_two_documents(slots: [i64; 2], finalized: bool) -> [DesignBodyRecipeOperand; 2] {
    let mut histories = Vec::new();
    let mut operands = Vec::new();
    let mut recipes = Vec::new();
    let mut scopes = Vec::new();
    let mut spaces = Vec::new();
    for (part, slot) in slots.into_iter().enumerate() {
        let id = |id: String| if part == 1 { in_part(&id) } else { id };
        let links: Links<'_> = &[(slot, "1092", 7)];
        for (source, states) in [
            ("a", [(2, &[(1, "301", 7)][..]), (1, &[(1, "301", 7)][..])]),
            ("b", [(7, links), (6, links)]),
        ] {
            let mut history = history(source, &states);
            history.id = id(history.id);
            histories.push(history);
        }
        for mut operand in [
            operand(TARGET, 1, CONTEXTS[0], 1),
            operand(TOOL, 3, CONTEXTS[1], 1),
        ] {
            operand.id = id(operand.id);
            operand.recipe_id = format!("{part}-{}", operand.recipe_id);
            operands.push(operand);
        }
        for mut recipe in [recipe(TARGET, "301", 7), recipe(TOOL, "1092", 7)] {
            recipe.id = format!("{part}-{}", recipe.id);
            recipes.push(recipe);
        }
        let mut scope = combine();
        scope.id = id(scope.id);
        scopes.push(scope);
        for mut space in components() {
            space.id = id(space.id);
            spaces.push(space);
        }
    }
    if finalized {
        crate::history::discard_projection_caches(&mut histories[2..]);
        operands[3].resolved_body_slot = None;
        operands[3].component_body = Some(DesignComponentBody {
            brep_source: "b.smbh".into(),
            slot: slots[1],
            named_by_node: false,
            named_by_chain: false,
        });
    }
    bind_combine_tools(
        &mut operands,
        &recipes,
        &scopes,
        sources(&spaces),
        &histories,
        &mut Vec::new(),
    );
    let [_, root, _, part] = <[_; 4]>::try_from(operands).expect("two tools and two targets");
    [root, part]
}

#[test]
fn a_tool_selects_the_body_of_the_component_in_its_own_document() {
    for finalized in [false, true] {
        let tools = bound_in_two_documents([5, 6], finalized);
        assert_eq!(
            tools.map(|tool| tool.component_body.map(|body| body.slot)),
            [Some(5), Some(6)]
        );
    }
}

fn carrier(stream: &str, record: u32, component: u64) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("{stream}:design-component-occurrence#{record}"),
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: record,
        byte_offset: u64::from(record),
        component_record_index: component,
        component_guid: "11111111-2222-4333-8444-555555555555"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: format!("{record:08}-bbbb-4ccc-8ddd-eeeeeeeeeeee")
            .try_into()
            .unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 0,
    })
    .unwrap()
}

fn instances(
    carrier: &DesignComponentOccurrence,
    count: usize,
) -> Vec<cadmpeg_ir::products::Occurrence> {
    (0..count)
        .map(|index| {
            let mut occurrence = cadmpeg_ir::products::Occurrence::new(
                cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{index}"))
                    .unwrap(),
                cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#30").unwrap(),
                Some(cadmpeg_ir::transform::Transform::identity()),
            );
            occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier.id.clone());
            occurrence
        })
        .collect()
}

#[test]
fn a_tool_of_a_component_that_is_placed_several_times_is_charged() {
    let charged = |tool_links: Links<'_>, carriers: &[DesignComponentOccurrence], count| {
        let spaces = components();
        let operands = bound(CONTEXTS[1], 1, 7, tool_links, &spaces);
        let occurrences = instances(&carriers[0], count);
        tool_occurrence_losses(&operands, &[], &spaces, carriers, &occurrences)
            .into_iter()
            .map(|loss| loss.code)
            .collect::<Vec<_>>()
    };
    let expected = [crate::loss::F3dLossCode::FeatureOccurrencePathUnresolved.kind()];
    let links: Links<'_> = &[(5, "1092", 7)];
    let one = [carrier(STREAM, 400, 30)];
    assert!(charged(links, &one, 1).is_empty());
    assert_eq!(charged(links, &one, 2), expected);
    let twice = [carrier(STREAM, 400, 30), carrier(STREAM, 401, 30)];
    assert_eq!(charged(links, &twice, 1), expected);
    let others = [
        carrier(STREAM, 400, 30),
        carrier(STREAM, 401, 10),
        carrier("f3d:Other/BulkStream.dat", 402, 30),
    ];
    assert!(charged(links, &others, 1).is_empty());
    assert!(charged(&[], &twice, 2).is_empty());
}

#[test]
fn a_split_tool_whose_group_stores_its_places_is_charged_by_its_pick() {
    use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
    use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

    let operands = split(CONTEXTS[1], CONTEXTS[0], &[(5, "1092", 7)]);
    let carriers = [carrier(STREAM, 400, 30)];
    for (group_record_index, charged) in [(TOOL_GROUP, 0), (TARGET_GROUP, 1)] {
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#100"),
            DesignFeatureKind::Split,
            100,
        )
        .unwrap();
        let place = || DesignOccurrencePlace {
            keys: Vec::new(),
            placement: SketchPlacementMatrix::IDENTITY,
        };
        scope.operand_places = vec![DesignProfilePlaces {
            group_record_index,
            own: place(),
            source: place(),
        }];
        let losses = tool_occurrence_losses(
            &operands,
            &[scope],
            &components(),
            &carriers,
            &instances(&carriers[0], 2),
        );
        assert_eq!(losses.len(), charged, "{group_record_index}");
    }
}

const TOOL_GROUP: u32 = 200;
const TARGET_GROUP: u32 = 104;

/// The tool and the target of a `Split`. The tool has the context `tool` and the
/// target the context `target`.
fn split(tool: &str, target: &str, links: Links<'_>) -> [DesignBodyRecipeOperand; 2] {
    let b = history("b", &[(7, links), (6, links)]);
    split_with(operand(TOOL, 1, tool, 1), target, b)
}

fn split_with(
    tool: DesignBodyRecipeOperand,
    target: &str,
    b: AsmHistory,
) -> [DesignBodyRecipeOperand; 2] {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::Split,
        100,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members =
                ReferenceRun::unlocated(vec![TOOL_GROUP, TOOL, TARGET_GROUP, TARGET]);
            draft.frame_length = 200;
            draft.paired_byte_offset = 200;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut operands = [tool, operand(TARGET, 3, target, 1)];
    for (operand, group_record_index) in operands.iter_mut().zip([TOOL_GROUP, TARGET_GROUP]) {
        operand.owner = DesignOperandOwner::Group {
            group_record_index,
            group_member_ordinal: 0,
        };
    }
    bind_combine_tools(
        &mut operands,
        &[recipe(TARGET, "301", 7), recipe(TOOL, "1092", 7)],
        &[scope],
        sources(&components()),
        &[
            history("a", &[(2, &[(1, "301", 7)]), (1, &[(1, "301", 7)])]),
            b,
        ],
        &mut Vec::new(),
    );
    operands
}

#[test]
fn a_split_tool_of_another_component_selects_the_body_whose_last_link_its_recipe_stores() {
    let [tool, target] = split(CONTEXTS[1], CONTEXTS[0], &[(5, "1092", 7), (6, "1092", 8)]);
    assert_eq!(tool.component_body, Some(in_b(5, false)));
    assert_eq!(tool.resolved_body_slot, None);
    assert!(tool.resolved_body_face_slots.is_empty());
    assert_eq!(target.component_body, None);
    assert_eq!(target.resolved_body_slot, Some(1));
}

#[test]
fn a_split_tool_without_one_linked_body_elsewhere_selects_no_body_of_the_target() {
    let two: Links<'_> = &[(5, "1092", 7), (6, "1092", 7)];
    let other: Links<'_> = &[(5, "1092", 8)];
    for links in [two, other] {
        let [tool, target] = split(CONTEXTS[1], CONTEXTS[0], links);
        assert_eq!(tool.component_body, None);
        assert_eq!(tool.resolved_body_slot, None);
        assert!(tool.resolved_body_face_slots.is_empty());
        assert_eq!(target.resolved_body_slot, Some(1));
    }
}

#[test]
fn a_split_tool_that_is_not_shown_to_be_elsewhere_keeps_its_reading() {
    let one: Links<'_> = &[(5, "1092", 7)];
    let unknown = "33333333-3333-3333-3333-333333333333";
    for (tool, target, links) in [
        (CONTEXTS[1], CONTEXTS[1], one),
        (CONTEXTS[1], unknown, one),
        (unknown, CONTEXTS[0], one),
    ] {
        let [tool, _] = split(tool, target, links);
        assert_eq!(tool.component_body, None);
        assert_eq!(tool.resolved_body_slot, Some(1));
    }
}

const SECOND_TOOL: u32 = 401;
const TARGET_BODY: u32 = 71;
const TOOL_BODY: u32 = 72;
const OTHER_BODY: u32 = 73;

fn pair(entity: u32, blob: &str, slot: i64, current: bool) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        id: format!("{STREAM}:design-body-binding#{entity}"),
        stream: "Design/BulkStream.dat".into(),
        pair_count: 1,
        pair_ordinal: 0,
        asm_body_key: u64::try_from(slot).unwrap(),
        asm_body_key_offset: u64::from(entity),
        entity_suffix: u64::from(entity),
        entity_suffix_offset: u64::from(entity) + 8,
        blob_name: format!("BREP.{blob}.smbh"),
        blob_name_offset: u64::from(entity) + 30,
        body: current.then(|| {
            cadmpeg_ir::ids::BodyId::mint(format!("f3d:brep/{blob}.smbh/brep:entity#{slot}"))
                .unwrap()
        }),
        component_owner: None,
        component_owner_unresolved: false,
        history_only: !current,
        selector_ordinal: false,
        consumers: Vec::new(),
    })
    .unwrap()
}

/// The bodies of the two tools of a `Combine`, tools of the component of the
/// history `b`. The recipe of the first stores `selector`; the last link of slot
/// 5 stores selector 7. The recipe of the second always names slot 5.
fn tools_with_nodes(
    selector: u32,
    nodes: [Option<u32>; 3],
    pairs: &[DesignBodyBinding],
) -> [Option<DesignComponentBody>; 2] {
    tools_with_links(&[(5, "1092", 7), (6, "1092", 8)], selector, nodes, pairs)
}

fn tools_with_links(
    links: Links<'_>,
    selector: u32,
    [target_node, tool_node, second_node]: [Option<u32>; 3],
    pairs: &[DesignBodyBinding],
) -> [Option<DesignComponentBody>; 2] {
    let node = |entity: u32| DesignCombineBodyNode {
        record_index: entity + 100,
        body_entity_suffix: entity,
        creating_scope_record_index: 90,
    };
    let mut scope = combine();
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("Combine payload");
    };
    let operation = slot.operation.as_mut().unwrap();
    operation.target_body_node = target_node.map(node);
    operation.tools.first.body_node = tool_node.map(node);
    let mut second = operation.tools.first.clone();
    second.record_index = SECOND_TOOL;
    second.body_node = second_node.map(node);
    operation.tools.additional.push(second);
    let mut operands = [
        operand(TARGET, 1, CONTEXTS[0], 1),
        operand(TOOL, 3, CONTEXTS[1], 1),
        operand(SECOND_TOOL, 5, CONTEXTS[1], 1),
    ];
    let spaces = components();
    bind_combine_tools(
        &mut operands,
        &[
            recipe(TARGET, "301", 7),
            recipe(TOOL, "1092", selector),
            recipe(SECOND_TOOL, "1092", 7),
        ],
        &[scope],
        ComponentSources {
            naming_spaces: &spaces,
            bindings: pairs,
        },
        &[
            history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
            history("b", &[(7, links), (6, links)]),
        ],
        &mut Vec::new(),
    );
    let [_, tool, second] = operands;
    [tool.component_body, second.component_body]
}

fn in_b(slot: i64, named_by_node: bool) -> DesignComponentBody {
    DesignComponentBody {
        brep_source: "b.smbh".into(),
        slot,
        named_by_node,
        named_by_chain: false,
    }
}

#[test]
fn a_tool_whose_recipe_names_no_body_takes_the_body_of_its_node() {
    let pairs = [
        pair(TARGET_BODY, "a", 1, true),
        pair(TOOL_BODY, "b", 6, true),
    ];
    let nodes = [Some(TARGET_BODY), Some(TOOL_BODY), None];
    assert_eq!(
        tools_with_nodes(9, nodes, &pairs),
        [in_b(6, true), in_b(5, false)].map(Some)
    );
    assert_eq!(
        tools_with_nodes(8, nodes, &[pair(TOOL_BODY, "b", 4, true)]),
        [in_b(6, false), in_b(5, false)].map(Some),
        "the recipe names slot 6 and the node slot 4"
    );
}

#[test]
fn a_node_that_names_no_current_body_of_the_component_binds_nothing() {
    let nodes = [Some(TARGET_BODY), Some(TOOL_BODY), None];
    let target = pair(TARGET_BODY, "a", 1, true);
    for pairs in [
        vec![target.clone()],
        vec![target.clone(), pair(TOOL_BODY, "a", 6, true)],
        vec![target.clone(), pair(TOOL_BODY, "b", 6, false)],
        vec![
            target,
            pair(TOOL_BODY, "b", 6, true),
            pair(TOOL_BODY, "b", 4, true),
        ],
    ] {
        assert_eq!(
            tools_with_nodes(9, nodes, &pairs),
            [None, Some(in_b(5, false))]
        );
    }
}

#[test]
fn a_node_selects_among_the_bodies_that_its_recipe_links() {
    let links: Links<'_> = &[(4, "1092", 8), (5, "1092", 7), (6, "1092", 8)];
    let nodes = [Some(TARGET_BODY), Some(TOOL_BODY), None];
    for (slot, bound) in [(6, Some(in_b(6, true))), (9, None)] {
        assert_eq!(
            tools_with_links(links, 8, nodes, &[pair(TOOL_BODY, "b", slot, true)]),
            [bound, Some(in_b(5, false))],
            "the recipe links slots 6 and 4, and the node names slot {slot}"
        );
    }
}

#[test]
fn a_node_that_shares_its_body_with_another_operand_binds_nothing() {
    let pairs = [
        pair(TARGET_BODY, "a", 1, true),
        pair(TOOL_BODY, "b", 6, true),
        pair(OTHER_BODY, "b", 5, true),
    ];
    for nodes in [
        [Some(TOOL_BODY), Some(TOOL_BODY), None],
        [Some(TARGET_BODY), Some(TOOL_BODY), Some(TOOL_BODY)],
        [Some(TARGET_BODY), Some(OTHER_BODY), None],
    ] {
        assert_eq!(
            tools_with_nodes(9, nodes, &pairs),
            [None, Some(in_b(5, false))],
            "{nodes:?}"
        );
    }
}

fn by_chain(slot: i64) -> DesignComponentBody {
    DesignComponentBody {
        named_by_chain: true,
        ..in_b(slot, false)
    }
}

/// A tool of the component of the history `b` whose recipe stores the links
/// 1090:1, 1091:2 and 1092:7.
fn chained_tool() -> DesignBodyRecipeOperand {
    let mut tool = operand(TOOL, 3, CONTEXTS[1], 1);
    tool.earlier_links = [("1090", 1), ("1091", 2)]
        .map(|(design_id, design_reference)| DesignBodyLink {
            design_id: design_id.into(),
            design_reference,
        })
        .into();
    tool
}

const TWO_LAST_LINKS: recipe_chains::Bodies<'_> = &[
    (5, &[("1090", 1), ("1091", 2), ("1092", 7)]),
    (6, &[("1090", 1), ("1091", 2), ("1092", 8), ("1092", 7)]),
];
const EDITED: recipe_chains::Bodies<'_> = &[
    (5, &[("1090", 1), ("1093", 3)]),
    (6, &[("1090", 1), ("1091", 2), ("1093", 3)]),
];

#[test]
fn a_tool_whose_last_link_names_no_single_body_takes_the_body_of_all_its_links() {
    for (bodies, slot_of_tool) in [(TWO_LAST_LINKS, 5), (EDITED, 6)] {
        let mut scope = combine();
        let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
            panic!("Combine payload");
        };
        let tools = &mut slot.operation.as_mut().unwrap().tools;
        let mut further = tools.first.clone();
        further.record_index = SECOND_TOOL;
        tools.additional.push(further);
        let recipes = [
            recipe(TARGET, "301", 7),
            recipe(TOOL, "1092", 7),
            recipe(SECOND_TOOL, "1093", 8),
        ];
        let histories = [
            history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
            recipe_chains::history("b", &[bodies]),
        ];
        let mut operands = [
            operand(TARGET, 1, CONTEXTS[0], 1),
            chained_tool(),
            operand(SECOND_TOOL, 5, CONTEXTS[1], 1),
        ];
        bind_combine_tools(
            &mut operands,
            &recipes,
            &[scope],
            sources(&components()),
            &histories,
            &mut Vec::new(),
        );
        let [_, tool, second] = operands;
        assert_eq!(tool.component_body, Some(by_chain(slot_of_tool)));
        assert_eq!(tool.resolved_body_slot, None);
        assert_eq!(second.component_body, None);
    }
}

#[test]
fn two_tools_that_share_a_body_by_their_links_take_none() {
    let mut scope = combine();
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("Combine payload");
    };
    let tools = &mut slot.operation.as_mut().unwrap().tools;
    let mut further = tools.first.clone();
    further.record_index = SECOND_TOOL;
    tools.additional.push(further);
    let mut second = operand(SECOND_TOOL, 5, CONTEXTS[1], 1);
    second.earlier_links = chained_tool().earlier_links;
    let mut operands = [operand(TARGET, 1, CONTEXTS[0], 1), chained_tool(), second];
    bind_combine_tools(
        &mut operands,
        &[
            recipe(TARGET, "301", 7),
            recipe(TOOL, "1092", 7),
            recipe(SECOND_TOOL, "1092", 7),
        ],
        &[scope],
        sources(&components()),
        &[
            history("a", &[(2, &[(1, "1092", 7)]), (1, &[(1, "301", 7)])]),
            recipe_chains::history("b", &[TWO_LAST_LINKS]),
        ],
        &mut Vec::new(),
    );
    assert!(operands.iter().all(|tool| tool.component_body.is_none()));
}

#[test]
fn a_split_tool_takes_the_body_of_all_its_links() {
    let b = recipe_chains::history("b", &[EDITED]);
    let [tool, _] = split_with(chained_tool(), CONTEXTS[0], b);
    assert_eq!(tool.component_body, Some(by_chain(6)));
    assert_eq!(tool.resolved_body_slot, None);
}
