// SPDX-License-Identifier: Apache-2.0

use super::{bind_body_operands, bind_combine_tools, tool_occurrence_losses};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::feature::combine::{
    BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
    DesignCombineOperation, DesignCombineTools,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::records::identity::RecordedValue;
use crate::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector, DesignComponentBodyContext, DesignComponentNamingSpace,
};
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignComponentBody, DesignOperandOwner,
};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CONTEXTS: [&str; 2] = [
    "11111111-1111-1111-1111-111111111111",
    "22222222-2222-2222-2222-222222222222",
];
const TARGET: u32 = 101;
const TOOL: u32 = 201;

/// The last design link of each body: the body slot, the Design id and the
/// Design reference.
type Links<'a> = &'a [(i64, &'a str, i64)];

/// The history of the BREP stream `source` with one state for each entry of
/// `states`, newest first: the state id and the last design link of each body.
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
        id: format!("{STREAM}:design-body-recipe-operand#{record}"),
        scope_record_index: 100,
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: ordinal,
        },
        record_index: record,
        byte_offset: 0,
        class_tag: "365".to_owned().try_into().unwrap(),
        asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 56,
        context_id: context.to_owned().try_into().unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: vec![DesignBodyRecipeReference {
            design_reference: 1092,
            design_reference_offset: 25,
            form: 33,
            form_offset: 33,
            candidate_faces: Vec::new(),
            preceding_candidate_faces: Vec::new(),
            preceding_body_slots: Vec::new(),
        }],
        nested_record_index: u64::from(record) + 3,
        nested_record_index_offset: 38,
        recipe_id: format!("recipe-{record}"),
        resolved_face_slot: None,
        resolved_body_state_id: Some(1),
        resolved_body_slot: Some(slot),
        resolved_body_face_slots: vec![10],
        next_record_index: record + 4,
        next_byte_offset: 256,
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

fn combine() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::Combine,
        100,
    );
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
        component_record_index: record,
        context_uuid: format!("{record:08}-3333-3333-3333-333333333333")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(DesignComponentBodyContext {
            uuid: context.to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: blobs
                .iter()
                .map(|blob| format!("BREP.{blob}.smbh"))
                .collect(),
        }),
    }
}

/// The target and the tool of a `Combine` in the history `a`, after the tool
/// with the context `context` took the slot `slot` of that history. The tool
/// recipe stores the design link (1092, `selector`).
fn bound(
    context: &str,
    slot: i64,
    selector: u32,
    component_links: Links<'_>,
    naming_spaces: &[DesignComponentNamingSpace],
) -> [DesignBodyRecipeOperand; 2] {
    charged(context, slot, selector, component_links, naming_spaces).0
}

/// `bound` with the losses after the binding, each with the position of its
/// operand. Before it, the target and the tool have one loss each.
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
        naming_spaces,
        &histories,
        &mut losses,
    );
    (operands, losses)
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

#[test]
fn a_tool_of_the_component_of_the_target_selects_another_slot_than_the_target() {
    for naming_spaces in [&components()[..], &[]] {
        for (slot, expected) in [(1, None), (4, Some(4))] {
            let [target, tool] = bound(CONTEXTS[0], slot, 7, &[(5, "1092", 7)], naming_spaces);
            assert_eq!(target.resolved_body_slot, Some(1));
            assert_eq!(tool.resolved_body_slot, expected);
            assert_eq!(tool.component_body, None);
        }
    }
}

#[test]
fn a_tool_of_a_component_without_one_history_selects_no_body() {
    for blobs in [&[][..], &["b", "c"][..], &["c"][..]] {
        let spaces = [
            naming_space(10, CONTEXTS[0], &["a"]),
            naming_space(30, CONTEXTS[1], blobs),
        ];
        for slot in [1, 4] {
            let [_, tool] = bound(CONTEXTS[1], slot, 7, &[(5, "1092", 7)], &spaces);
            assert_eq!(tool.resolved_body_slot, None);
            assert_eq!(tool.component_body, None);
        }
    }
}

#[test]
fn a_context_that_no_definition_stores_leaves_the_slot_of_the_tool() {
    let mut spaces = components();
    spaces[1].body_context = None;
    let [_, tool] = bound(CONTEXTS[1], 4, 7, &[(5, "1092", 7)], &spaces);
    assert_eq!(tool.resolved_body_slot, Some(4));
    let [_, tool] = bound(CONTEXTS[1], 1, 7, &[(5, "1092", 7)], &spaces);
    assert_eq!(tool.resolved_body_slot, None);
}

#[test]
fn a_tool_with_another_context_of_no_known_component_is_charged_for_its_slot() {
    let inferred = F3dLossCode::HistoricalBodyRecipeHistoryInferred.kind();
    let codes = |context: &str, slot, spaces: &[DesignComponentNamingSpace]| {
        charged(context, slot, 7, &[(5, "1092", 7)], spaces)
            .1
            .into_iter()
            .filter(|(_, loss)| loss.code == inferred)
            .map(|(position, loss)| {
                assert!(
                    loss.message.contains("operand#201 of scope 100")
                        && loss.message.contains("slot 4"),
                    "{}",
                    loss.message
                );
                position
            })
            .collect::<Vec<_>>()
    };
    for unknown in [0, 1] {
        let mut spaces = components();
        spaces[unknown].body_context = None;
        assert_eq!(codes(CONTEXTS[1], 4, &spaces), [1]);
        assert!(codes(CONTEXTS[1], 1, &spaces).is_empty());
        assert!(codes(CONTEXTS[0], 4, &spaces).is_empty());
    }
    assert!(codes(CONTEXTS[1], 4, &components()).is_empty());
}

#[test]
fn a_tool_that_loses_its_slot_loses_the_losses_of_that_slot() {
    let kept = |context: &str, slot| {
        charged(context, slot, 7, &[(5, "1092", 7)], &components())
            .1
            .into_iter()
            .map(|(position, _)| position)
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(CONTEXTS[0], 4), [0, 1]);
    assert_eq!(kept(CONTEXTS[0], 1), [0]);
    assert_eq!(kept(CONTEXTS[1], 4), [0]);
}

#[test]
fn a_tool_of_another_component_loses_the_inferred_history_of_its_state_pair() {
    let histories = ["a", "b"].map(|source| history(source, &[(2, &[]), (1, &[])]));
    let inferred = |context: &str| {
        let mut operands = [
            operand(TARGET, 1, CONTEXTS[0], 1),
            operand(TOOL, 3, context, 4),
        ];
        for operand in &mut operands {
            for reference in operand.reference_bindings_mut() {
                *reference.candidate_faces =
                    vec![FaceId::mint("f3d:brep/a.smbh/brep:entity#1").unwrap()];
            }
        }
        bind_body_operands(
            &mut operands,
            &[recipe(TARGET, "301", 7), recipe(TOOL, "1092", 7)],
            &[combine()],
            &components(),
            &histories,
        )
        .unwrap()
        .into_iter()
        .filter(|(_, loss)| loss.code == F3dLossCode::HistoricalBodyRecipeHistoryInferred.kind())
        .map(|(position, _)| position)
        .collect::<Vec<_>>()
    };
    assert_eq!(inferred(CONTEXTS[0]), [0, 1]);
    assert_eq!(inferred(CONTEXTS[1]), [0]);
}

/// `id` in the archive member with the document prefix `part@`.
fn in_part(id: &str) -> String {
    crate::ids::qualify(id, "part").expect("a scoped identity")
}

/// The tools of one `Combine` in the root document and in the member `part`.
/// Both documents name the same component histories `a` and `b`, and `slot` is
/// the body of `b` that the recipe of the tool stores in each. The histories
/// of `part` have released their projection rows when `finalized` is set.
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
        });
    }
    bind_combine_tools(
        &mut operands,
        &recipes,
        &scopes,
        &spaces,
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

/// The first occurrence `record` of the component `component` in `stream`.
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

/// `count` expanded instances of `carrier`.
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
        tool_occurrence_losses(&operands, &spaces, carriers, &occurrences)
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
