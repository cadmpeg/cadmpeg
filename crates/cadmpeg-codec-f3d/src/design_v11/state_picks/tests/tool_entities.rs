// SPDX-License-Identifier: Apache-2.0
//! The `Combine` tools whose selections store the entities of their bodies.

use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::{BooleanOp, NativeOptions};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, PickContext, PickTarget, StepRef};

use super::tail_bodies::{held_topology, pair_wire};
use super::*;
use crate::design_v11::body::tests::{noted_with, occurrence, picks, Document, Stated};
use crate::design_v11::extrude::tests::profile_place::{component, path, place, raised};
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::feature::combine::{
    BooleanKind, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
    DesignCombineOperation, DesignCombineToolEntity, DesignCombineToolPlaces, DesignCombineTools,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::recipes::{
    DesignComponentBodyContext, DesignComponentNamingSpace,
};

const CONTEXTS: [&str; 2] = [
    "11111111-1111-1111-1111-111111111111",
    "22222222-2222-2222-2222-222222222222",
];
const BLOBS: [&str; 2] = ["BREP.b.smbh", "BREP.c.smbh"];
const BODIES: [&str; 2] = [
    "f3d:brep/b.smbh/brep:entity#1",
    "f3d:brep/c.smbh/brep:entity#1",
];
const ENTITIES: [u32; 2] = [7301, 7402];
const TARGET: u32 = 20;
const TOOLS: [u32; 2] = [31, 41];

fn tool(index: usize) -> DesignCombineToolEntity {
    DesignCombineToolEntity {
        record_index: TOOLS[index],
        body_entity_suffix: ENTITIES[index],
        context_id: CONTEXTS[index].to_owned().try_into().unwrap(),
        located: Some(DesignCombineToolPlaces {
            context_id: CONTEXTS[index].to_owned().try_into().unwrap(),
            places: DesignProfilePlaces {
                group_record_index: TOOLS[index] - 1,
                own: place(&[], 0.0),
                source: place(&["1"], 1.0),
            },
        }),
    }
}

fn scope_of(entities: Vec<DesignCombineToolEntity>) -> DesignParameterScope {
    let selection = |record_index| DesignCombineBodySelection {
        record_index,
        external_identity: None,
        legacy_external_identity: None,
        body_node: None,
    };
    let mut scope = scope_at(DesignFeatureKind::Combine, SCOPE);
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("a Combine scope")
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::OperandLists,
        operation: BooleanKind::Cut,
        operation_offset: 0,
        keep_tools: true,
        keep_tools_offset: 0,
        target_record_index: TARGET,
        target_body_node: None,
        tools: DesignCombineTools {
            first: selection(TOOLS[0]),
            additional: vec![selection(TOOLS[1])],
        },
        destination: DesignCombineDestination::default(),
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    scope.combine_tool_entities = entities;
    scope
}

fn naming_space(index: usize) -> DesignComponentNamingSpace {
    let record = 50 + 10 * u64::try_from(index).unwrap();
    DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: CONTEXTS[index].to_owned().try_into().unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(DesignComponentBodyContext {
            definition_record_index: record + 1,
            uuid: CONTEXTS[index].to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: vec![BLOBS[index].to_owned()],
        }),
    }
}

fn binding(index: usize) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        blob_name: BLOBS[index].into(),
        body: Some(BodyId::mint(BODIES[index]).unwrap()),
        ..pair_wire(index.try_into().unwrap(), ENTITIES[index].into())
    })
    .unwrap()
}

type Bound = (Vec<Option<Vec<EntityRef>>>, Vec<Mark>, Vec<LossNote>);

/// The bodies of the two tools `entities` of a Combine whose input state holds
/// `held`. Each pick states the occurrence of its component.
fn bound(entities: Vec<DesignCombineToolEntity>, map: &[usize], held: &[&str]) -> Bound {
    let scope = scope_of(entities);
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let base_id = base.id.clone();
    let tools = TOOLS.map(|record| {
        let mut pick = crate::design_v11::read::named(PickTarget::Native { within: None }, record);
        pick.context = Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence(&record.to_string())),
            configuration: None,
        }])));
        pick
    });
    let combine = feature(
        "f3d:model:feature#combine",
        Some(&scope.id),
        FeatureOperation::Combine(Box::new(Combine {
            target: None,
            tools: crate::design_v11::selections::selection(tools.to_vec()).unwrap(),
            op: Some(BooleanOp::Cut),
            tools_after: Some(ToolDisposition::Kept),
            new_component: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
    );
    let (mut ir, definition) = base_ir(vec![base, combine], Some((&base_id, held_topology(held))));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_component_naming_spaces = vec![naming_space(0), naming_space(1)];
    records.design_body_bindings = map.iter().map(|index| binding(*index)).collect();
    let (mut marks, mut losses) = (Vec::new(), Vec::new());
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Combine(combine) = &ir.design.features[1].definition.operation else {
        panic!("expected a Combine")
    };
    let resolved = picks(&combine.tools).iter();
    let resolved = resolved.map(|pick| pick.resolved.clone()).collect();
    (resolved, marks, losses)
}

fn body(index: usize) -> Option<Vec<EntityRef>> {
    Some(vec![EntityRef::Body(BodyId::mint(BODIES[index]).unwrap())])
}

#[test]
fn each_tool_takes_the_body_that_the_body_map_gives_for_its_entity() {
    let (resolved, marks, losses) = bound(vec![tool(0), tool(1)], &[0, 1], &BODIES);
    assert_eq!(resolved, [body(0), body(1)]);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(marks.len(), 2);
    assert!(marks
        .iter()
        .all(|mark| mark.exactness == Exactness::Derived));
}

#[test]
fn a_tool_that_does_not_read_leaves_the_body_of_the_other_tool() {
    let elsewhere = DesignCombineToolEntity {
        context_id: CONTEXTS[0].to_owned().try_into().unwrap(),
        ..tool(1)
    };
    let nowhere = DesignCombineToolEntity {
        context_id: "33333333-3333-3333-3333-333333333333"
            .to_owned()
            .try_into()
            .unwrap(),
        ..tool(1)
    };
    let both: &[usize] = &[0, 1];
    for (second, map, held, reason) in [
        (elsewhere, both, &BODIES[..], "outside the component"),
        (nowhere, both, &BODIES[..], "no component"),
        (tool(1), &both[..1], &BODIES[..], "no single body"),
        (tool(1), both, &BODIES[..1], "no input state"),
    ] {
        let (resolved, _, losses) = bound(vec![tool(0), second], map, held);
        assert_eq!(resolved, [body(0), None], "{reason}");
        let [loss] = losses.as_slice() else {
            panic!("{reason}: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureCombineToolEntityUnbound.kind()
        );
        assert!(loss.message.contains(reason), "{}", loss.message);
    }
}

fn located_elsewhere() -> DesignCombineToolEntity {
    let mut tool = tool(1);
    tool.located.as_mut().unwrap().context_id = CONTEXTS[0].to_owned().try_into().unwrap();
    tool
}

#[test]
fn a_tool_whose_locator_names_another_component_keeps_its_body_as_an_inference() {
    let (resolved, marks, losses) = bound(vec![tool(0), located_elsewhere()], &[0, 1], &BODIES);
    assert_eq!(resolved, [body(0), body(1)]);
    assert!(losses.is_empty(), "{losses:?}");
    let exactness = marks.iter().map(|mark| mark.exactness).collect::<Vec<_>>();
    assert_eq!(exactness, [Exactness::Derived, Exactness::Inferred]);
}

/// The picks of the tools of a Combine of the root component, whose tool
/// component stands at the height `z` in millimetres.
fn stated(entities: Vec<DesignCombineToolEntity>, z: f64) -> (Vec<Option<PickContext>>, Stated) {
    let mut document = Document::new([scope_of(entities)]).occurrences(&["1"]);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    let stated = document.stated();
    let FeatureOperation::Combine(combine) = &stated.operation else {
        panic!("expected a Combine")
    };
    let contexts = picks(&combine.tools)
        .iter()
        .map(|pick| pick.context.clone())
        .collect();
    (contexts, stated)
}

const UNPLACED: F3dLossCode = F3dLossCode::FeatureOccurrencePathUnresolved;
const MOVED: F3dLossCode = F3dLossCode::FeatureDesignOperandOmitted;

#[test]
fn a_tool_states_the_occurrence_that_its_locator_names() {
    let held = Some(PickContext::Occurrence(path(&["1"])));
    for (z, moved) in [(10.0, false), (30.0, true)] {
        let (contexts, stated) = stated(vec![tool(0)], z);
        assert_eq!(contexts, [held.clone(), None]);
        assert!(!stated.noted(UNPLACED), "{:?}", stated.losses);
        assert_eq!(noted_with(&stated, MOVED, "at the pick"), moved);
    }
}

#[test]
fn a_tool_without_a_named_occurrence_is_charged() {
    let unread = DesignCombineToolEntity {
        located: None,
        ..tool(1)
    };
    let mut absent = tool(1);
    absent.located.as_mut().unwrap().places.source = place(&["9"], 1.0);
    for (entity, reason) in [
        (located_elsewhere(), "another component"),
        (unread, "do not read"),
        (absent, "no occurrence"),
    ] {
        let (contexts, stated) = stated(vec![tool(0), entity], 10.0);
        assert!(contexts[0].is_some() && contexts[1].is_none(), "{reason}");
        assert!(noted_with(&stated, UNPLACED, reason), "{:?}", stated.losses);
    }
}
