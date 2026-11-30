// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
use cadmpeg_ir::features::evaluation::{
    FeatureEvaluation, FeatureInputTopology, FeatureResultMembers, HistoricalBodyWriter,
    HistoricalEdgeGeometry,
};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature as LegacyFeature, FeatureContent, FeatureDefinition, FeatureId,
};
use cadmpeg_ir::ids::{
    FeatureInputTopologyId, FeatureResultTopologyId, HistoricalBodyId, HistoricalEdgeId,
};
use cadmpeg_ir::units::UnitVector3;

use super::*;
use crate::feature::edge_selection::geometry::EdgeGeometry;
use crate::feature::operation::operands::{
    ChamferSize, EdgeRead, FaceRead, FilletSet, GeneratedEdge, InputEdge, InputFace,
};
use crate::feature::operation::Operation;

const FILLET: &str = "inventor:design:feature#fillet";
const STATE: &str = "inventor:design:feature-input#fillet";

fn edge(selector: u32) -> HistoricalEdgeId {
    HistoricalEdgeId::mint(format!("inventor:input-edge#fillet-{selector}")).expect("edge")
}

fn sample(selector: u32) -> HistoricalEdgeGeometry {
    let point = |values| json::from_value(cadmpeg_core::json!(values)).expect("point");
    HistoricalEdgeGeometry {
        edge: edge(selector),
        interior: point([1., 2., 3.]),
        tangent: Some(UnitVector3::X_AXIS),
        start: Some(point([0., 2., 3.])),
        end: Some(point([2., 2., 3.])),
        faces: DistinctMembers::default(),
        carrier: None,
        supports: Vec::new(),
    }
}

/// The input state of the fillet, which holds `edges` with one sample each.
fn input(edges: &[u32]) -> FeatureInputTopology {
    FeatureInputTopology {
        id: FeatureInputTopologyId::mint(STATE).expect("state"),
        input_of: FeatureId::mint(FILLET).expect("feature"),
        bodies: DistinctMembers::default(),
        faces: DistinctMembers::default(),
        edges: edges.iter().map(|selector| edge(*selector)).collect(),
        vertices: DistinctMembers::default(),
        face_owners: Vec::new(),
        face_geometry: Vec::new(),
        body_writers: Vec::new(),
        edge_geometry: edges.iter().map(|selector| sample(*selector)).collect(),
        native_ref: None,
    }
}

/// The edges `selectors` of the input state, with one sample each.
fn edges(selectors: &[u32]) -> EdgeRead {
    EdgeRead::Historical {
        state: FeatureInputTopologyId::mint(STATE).expect("state"),
        edges: selectors
            .iter()
            .map(|selector| {
                let sample = sample(*selector);
                InputEdge {
                    id: sample.edge,
                    selector: *selector,
                    sample: EdgeGeometry {
                        start: sample.start.expect("start"),
                        end: sample.end.expect("end"),
                        interior: sample.interior,
                        tangent: sample.tangent.expect("tangent"),
                    },
                }
            })
            .collect(),
        native: "inventor:pmdc:selection#fillet".to_owned(),
    }
}

fn length(value: f64) -> cadmpeg_ir::scalar::PositiveLength {
    cadmpeg_ir::scalar::PositiveLength::new(value).expect("length")
}

/// A fillet that rounds `edges`.
fn fillet(edges: EdgeRead) -> Operation {
    Operation::Fillet {
        sets: vec![FilletSet {
            edges,
            radius: length(2.0),
        }],
    }
}

/// The face `selector` of the input state.
fn face(selector: u32) -> InputFace {
    InputFace {
        id: cadmpeg_ir::ids::HistoricalFaceId::mint(format!(
            "inventor:input-face#fillet-{selector}"
        ))
        .expect("face"),
        selector,
    }
}

/// A part whose one feature states `operation` over its input state `input`.
fn part(input: FeatureInputTopology, operation: &Operation) -> CadIr {
    let mut ir = crate::test_support::root_part_ir();
    ir.model.features.push(LegacyFeature {
        product_definition: None,
        id: FeatureId::mint(FILLET).expect("id"),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(operation.definition().expect("copy")),
        native_ref: Some(RECORD.into()),
    });
    ir.model.feature_input_topologies.push(input);
    ir
}

const RECORD: &str = "inventor:pmdc:feature#fillet";

/// The nodes of the part's features, with `operations` as their records.
fn reads(
    ir: &CadIr,
    operations: &crate::feature::operation::Operations,
) -> crate::design_v11::Reads<'static> {
    crate::design_v11::Reads {
        nodes: crate::test_support::records::read_with(&ir.model.features, operations),
        ..crate::design_v11::Reads::EMPTY
    }
}

fn project_part(ir: &mut CadIr, operation: Operation) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let operations = BTreeMap::from([(RECORD.to_owned(), operation)]);
    let mut losses = Vec::new();
    let reads = reads(ir, &operations);
    crate::design_v11::project(
        &ctx,
        ir,
        &crate::feature::FeatureInventory::default(),
        crate::design_v11::ParameterRecords::default(),
        reads,
        &mut losses,
    )
    .expect("projection");
    restate(ir, reads.nodes, &std::collections::BTreeSet::new());
    assert!(
        !matches!(
            ir.design.features[0].definition.operation,
            FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
        ),
        "the fillet projects: {losses:?}"
    );
}

/// The `arena.omitted` losses of a CADIR write of `ir`.
fn omitted(ir: &CadIr) -> Vec<String> {
    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer does not refuse");
    plan.report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted")
        .map(|loss| loss.message.clone())
        .collect()
}

/// The picks of a typed fillet hold the source selector, interior point,
/// tangent and end points of each edge of its input state.
#[test]
fn a_typed_fillet_restates_its_input_state() {
    let operation = fillet(edges(&[7]));
    let mut ir = part(input(&[7]), &operation);
    project_part(&mut ir, operation);
    let restating = ir.model.restated().get(STATE).expect("restated");
    assert_eq!(
        restating
            .restaters()
            .map(|(by, _)| by)
            .next()
            .expect("restater"),
        &Restater::Record(FILLET.to_owned())
    );
    assert!(
        restating.cut_by(|_| true).expect("restater").is_empty(),
        "{:?}",
        restating.cut_by(|_| true).expect("restater")
    );
    let omitted = omitted(&ir);
    assert!(
        !omitted.iter().any(|message| message.contains(STATE)),
        "{omitted:?}"
    );
}

/// An edge that no pick names, and a body writer, stay charged as the
/// fields of the state the fillet states in part.
#[test]
fn unpicked_edges_and_body_writers_are_stated_in_part() {
    let mut state = input(&[7, 8]);
    state.bodies =
        std::iter::once(HistoricalBodyId::mint("inventor:input-body#fillet-1").expect("body"))
            .collect();
    state.body_writers = vec![HistoricalBodyWriter {
        body: HistoricalBodyId::mint("inventor:input-body#fillet-1").expect("body"),
        writer: FeatureId::mint(FILLET).expect("feature"),
    }];
    let operation = fillet(edges(&[7]));
    let mut ir = part(state, &operation);
    project_part(&mut ir, operation);
    let restating = ir.model.restated().get(STATE).expect("restated");
    assert_eq!(
        restating
            .cut_by(|_| true)
            .expect("restater")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        ["bodies", "body_writers", "edge_geometry", "edges"]
    );
    let omitted = omitted(&ir);
    assert!(
        omitted.iter().any(|message| message.contains(&format!(
            "stated in part: {STATE} (bodies, body_writers, edge_geometry, edges)"
        ))),
        "{omitted:?}"
    );
}

/// A feature whose operation stays native restates nothing of its input.
#[test]
fn a_native_operation_leaves_its_input_state_omitted() {
    let mut ir = part(input(&[7]), &fillet(edges(&[7])));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = reads(&ir, &BTreeMap::new());
    crate::design_v11::project(
        &ctx,
        &mut ir,
        &crate::feature::FeatureInventory::default(),
        crate::design_v11::ParameterRecords::default(),
        reads,
        &mut Vec::new(),
    )
    .expect("projection");
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Native { .. }
    ));
    restate(&mut ir, reads.nodes, &BTreeSet::new());
    assert!(ir.model.restated().get(STATE).is_none());
    let omitted = omitted(&ir);
    assert!(
        omitted.iter().any(|message| message.contains(STATE)),
        "{omitted:?}"
    );
}

const EXTRUDE: &str = "inventor:design:feature#extrude";
const RESULT: &str = "inventor:design:feature-result#extrude";
const BODY: &str = "inventor:pmdc:feature-property#body";
const SLOT: &str = "inventor:pmdc:feature-property#slot";

fn generated_fillet() -> Operation {
    fillet(EdgeRead::Generated {
        edges: vec![GeneratedEdge {
            feature: FeatureId::mint(EXTRUDE).expect("id"),
            local_id: cadmpeg_core::nonblank_literal!("edge-1"),
        }],
        native: "inventor:pmdc:selection#fillet".to_owned(),
    })
}

/// A part whose fillet rounds the generated edge `edge-1` of an extrude,
/// whose result holds `edges` and the body wrapper `BODY`.
fn generated_part(edges: &[&str]) -> CadIr {
    let mut ir = part(input(&[7]), &generated_fillet());
    ir.model.feature_input_topologies.clear();
    ir.model.features[0].ordinal = 1;
    let mut extrude = ir.model.features[0].clone();
    extrude.id = FeatureId::mint(EXTRUDE).expect("id");
    extrude.ordinal = 0;
    extrude.native_ref = Some("inventor:pmdc:feature#extrude".into());
    extrude
        .evaluation
        .set_definition(FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Unresolved {
                family: cadmpeg_ir::features::UnresolvedFamily::Extrude,
            },
        ));
    ir.model.features.insert(0, extrude);
    let name =
        |value: &str| cadmpeg_core::text::NonBlankString::new(value.to_owned()).expect("name");
    ir.model
        .feature_result_topologies
        .push(FeatureResultTopology::new(
            FeatureResultTopologyId::mint(RESULT).expect("result"),
            FeatureId::mint(EXTRUDE).expect("id"),
            FeatureResultMembers::new(
                vec![name(BODY)],
                Vec::new(),
                edges.iter().map(|edge| name(edge)).collect(),
                Vec::new(),
            )
            .expect("members"),
            Some(SLOT.to_owned()),
        ));
    ir
}

/// Decode → design → restatement with the native property records `properties`.
fn restate_part(ir: &mut CadIr, properties: &[&str]) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let operations = BTreeMap::from([(RECORD.to_owned(), generated_fillet())]);
    let reads = reads(ir, &operations);
    crate::design_v11::project(
        &ctx,
        ir,
        &crate::feature::FeatureInventory::default(),
        crate::design_v11::ParameterRecords::default(),
        reads,
        &mut Vec::new(),
    )
    .expect("projection");
    assert!(matches!(
        ir.design.features[1].definition.operation,
        FeatureOperation::Fillet(_)
    ));
    let properties = properties.iter().map(|id| (*id).to_owned()).collect();
    restate(ir, reads.nodes, &properties);
}

/// The native property records hold the body wrapper and the output slot,
/// and the later fillet's pick holds the generated edge, so the extrude
/// restates its result in full.
#[test]
fn a_result_whose_members_other_records_hold_is_restated_in_full() {
    let mut ir = generated_part(&["edge-1"]);
    restate_part(&mut ir, &[BODY, SLOT]);
    let restating = ir.model.restated().get(RESULT).expect("restated");
    assert_eq!(
        restating
            .restaters()
            .map(|(by, _)| by)
            .next()
            .expect("restater"),
        &Restater::Record(EXTRUDE.to_owned())
    );
    assert!(
        restating.cut_by(|_| true).expect("restater").is_empty(),
        "{:?}",
        restating.cut_by(|_| true).expect("restater")
    );
    let omitted = omitted(&ir);
    assert!(
        !omitted.iter().any(|message| message.contains(RESULT)),
        "{omitted:?}"
    );
}

/// An edge no pick names and an output slot no native record holds stay
/// charged as the fields of the result the extrude states in part.
#[test]
fn unpicked_edges_and_unheld_slots_are_stated_in_part() {
    let mut ir = generated_part(&["edge-1", "edge-2"]);
    restate_part(&mut ir, &[BODY]);
    let restating = ir.model.restated().get(RESULT).expect("restated");
    assert_eq!(
        restating
            .cut_by(|_| true)
            .expect("restater")
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        ["members", "native_ref"]
    );
    let omitted = omitted(&ir);
    assert!(
        omitted
            .iter()
            .any(|message| message
                .contains(&format!("stated in part: {RESULT} (members, native_ref)"))),
        "{omitted:?}"
    );
}

#[test]
fn an_unequal_distance_chamfer_restates_its_reference_face() {
    let mut input = input(&[41]);
    input.faces = [face(43).id].into_iter().collect();
    input.edge_geometry[0].faces = [face(43).id].into_iter().collect();
    let operation = Operation::Chamfer {
        edges: edges(&[41]),
        size: ChamferSize::TwoDistances {
            first: length(1.0),
            second: length(2.0),
            support: face(43),
        },
        flip: false,
    };
    let mut ir = part(input, &operation);
    project_part(&mut ir, operation);
    let FeatureOperation::Chamfer(chamfer) = &ir.design.features[0].definition.operation else {
        panic!("typed chamfer");
    };
    let reference = chamfer.sets[0]
        .reference
        .as_ref()
        .expect("support reference");
    let Picks::Named(picks) = &reference.picks else {
        panic!("named reference");
    };
    assert_eq!(
        picks.as_slice()[0].native.as_ref().expect("name").value,
        NativeNameValue::Integers(vec![43])
    );
    let losses = omitted(&ir);
    let message = losses
        .iter()
        .find(|message| message.contains(STATE))
        .expect("association is cut");
    assert!(message.contains("edge_geometry"), "{message}");
    assert!(!message.contains("faces"), "{message}");
}

#[test]
fn a_selector_covers_only_its_kind_and_input_anchor() {
    let mut input = input(&[7]);
    input.faces =
        [cadmpeg_ir::ids::HistoricalFaceId::mint("inventor:input-face#fillet-7").expect("face")]
            .into_iter()
            .collect();
    let recorded = fillet(edges(&[7]));
    let mut ir = part(input, &recorded);
    project_part(&mut ir, recorded);
    let operation = &mut ir.design.features[0].definition.operation;
    assert_eq!(
        input_cut(
            &ir.model.feature_input_topologies[0],
            &InputOperands::of(operation)
        ),
        ["faces"]
    );
    let FeatureOperation::Fillet(fillet) = operation else {
        panic!("fillet");
    };
    let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } = &mut fillet.sets[0]
    else {
        panic!("edge set");
    };
    edges.at = Anchor::Current;
    assert_eq!(
        input_cut(
            &ir.model.feature_input_topologies[0],
            &InputOperands::of(operation)
        ),
        ["faces", "edges", "edge_geometry"]
    );
}

#[test]
fn a_face_offset_states_its_historical_faces() {
    let mut input = input(&[]);
    input.faces = [face(43).id].into_iter().collect();
    let operation = Operation::OffsetFaces {
        faces: FaceRead::Historical {
            state: input.id.clone(),
            faces: vec![face(43)],
            unresolved: Vec::new(),
            native: "inventor:pmdc:selection#offset".to_owned(),
        },
        distance: cadmpeg_ir::scalar::Length::new(2.0).expect("length"),
    };
    let mut ir = part(input, &operation);
    project_part(&mut ir, operation);
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Offset(_)
    ));
    let losses = omitted(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains(STATE)),
        "{losses:?}"
    );
}
