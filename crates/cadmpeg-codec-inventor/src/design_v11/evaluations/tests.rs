// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::{Operation, SplitTool};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
use cadmpeg_ir::design::refs::RecordRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::topology::Body;

use super::*;
use crate::test_support::root_part_ir;

#[derive(Clone)]
struct FeatureRead {
    node: Node,
    operation: Option<Operation>,
}

fn feature(key: &str, ordinal: u64, kind: NodeKind, operation: Option<Operation>) -> FeatureRead {
    FeatureRead {
        node: Node {
            id: FeatureId::mint(format!("inventor:design:feature#{key}")).expect("id"),
            record: format!("inventor:pmdc:feature#{key}"),
            ordinal,
            name: Some(key.to_owned()),
            suppressed: Some(false),
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind,
        },
        operation,
    }
}

fn extrude(key: &str, ordinal: u64) -> FeatureRead {
    feature(
        key,
        ordinal,
        NodeKind::Feature("InventorFeature".into()),
        None,
    )
}

fn stored(key: &str, ordinal: u64) -> FeatureRead {
    feature(
        key,
        ordinal,
        NodeKind::Feature("InventorFeature".into()),
        Some(Operation::Stored {
            keys: Vec::new(),
            bodies: Vec::new(),
        }),
    )
}

fn split(key: &str, ordinal: u64) -> FeatureRead {
    feature(
        key,
        ordinal,
        NodeKind::Feature("InventorFeature".into()),
        Some(Operation::SplitBody {
            targets: crate::feature::maps::BodyOperand::one("inventor:pmdc:property#target".into()),
            tool: SplitTool::Surface {
                native: "inventor:pmdc:property#tool".into(),
            },
            extend: None,
        }),
    )
}

fn sketch(key: &str, ordinal: u64) -> FeatureRead {
    feature(key, ordinal, NodeKind::Sketch, None)
}

fn body(slot: u32) -> Body {
    json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:brep:entity#{slot}"),
        "kind": "solid",
    }))
    .expect("body")
}

fn history_body(key: &str, ordinal: u32, consumed: bool, slot: u32) -> HeldBody {
    HeldBody {
        id: Identity::new(format!("inventor:history-body:nest#h{ordinal:04}")).expect("id"),
        feature: FeatureId::mint(format!("inventor:design:feature#{key}")).expect("id"),
        role: if consumed { Role::Split } else { Role::Base },
        result_key_absent: false,
        slot: body(slot).id,
        ordinal,
        identifier: 12,
        stated: false,
    }
}

/// A part whose current geometry holds body slot 7, with `features` in its
/// timeline.
struct Fixture {
    ir: CadIr,
    nodes: Vec<Node>,
    operations: BTreeMap<String, Operation>,
}
impl std::ops::Deref for Fixture {
    type Target = CadIr;
    fn deref(&self) -> &CadIr {
        &self.ir
    }
}
impl std::ops::DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut CadIr {
        &mut self.ir
    }
}

fn part(features: Vec<FeatureRead>) -> Fixture {
    let mut ir = root_part_ir();
    ir.geometry.bodies.push(body(7));
    ir.model.product_definitions[0].bodies = vec![body(7).id];
    let mut nodes = Vec::new();
    let mut operations = BTreeMap::new();
    for feature in features {
        if let Some(operation) = feature.operation {
            operations.insert(feature.node.record.clone(), operation);
        }
        nodes.push(feature.node);
    }
    Fixture {
        ir,
        nodes,
        operations,
    }
}

/// A decoded state that holds `bodies`.
fn state(bodies: Vec<Body>) -> StateRecords {
    StateRecords {
        geometry: Topology {
            bodies,
            ..Topology::default()
        },
        ..StateRecords::default()
    }
}

/// State 0 holds body slot 9 in place of the current body.
fn states() -> BTreeMap<u32, StateRecords> {
    BTreeMap::from([(0, state(vec![body(9)]))])
}

fn bound_history(
    feature: &str,
    kind: &str,
    after: u32,
    body_key: Option<i64>,
) -> FeatureHistoryState {
    FeatureHistoryState {
        id: format!("inventor:pmdc:feature-history-state#{feature}"),
        feature: format!("inventor:pmdc:feature#{feature}"),
        source_index: after,
        kind: kind.to_owned(),
        state_after: Some(StateRef {
            ordinal: after,
            state_id: 12 + i64::from(after),
        }),
        state_before: after.checked_sub(1),
        body_key,
        result_key: None,
        binding: Binding::Bound,
    }
}

fn project_part(
    ir: &mut Fixture,
    bodies: &[HeldBody],
    states: &BTreeMap<u32, StateRecords>,
) -> Vec<LossNote> {
    project_retaining(ir, bodies, states).0
}

/// Project `ir` and return the losses and the undecoded records that the
/// stated states reference.
fn project_retaining(
    ir: &mut Fixture,
    bodies: &[HeldBody],
    states: &BTreeMap<u32, StateRecords>,
) -> (Vec<LossNote>, Vec<(u32, UnknownRecord)>) {
    project_over(ir, bodies, states, Vec::new())
}

/// Project `ir` into a document that already holds the undecoded records
/// `document`, and return the losses and the undecoded records that the
/// stated states reference.
fn project_over(
    ir: &mut Fixture,
    bodies: &[HeldBody],
    states: &BTreeMap<u32, StateRecords>,
    document: Vec<UnknownRecord>,
) -> (Vec<LossNote>, Vec<(u32, UnknownRecord)>) {
    project_with_evidence(
        ir,
        Evidence {
            bodies,
            active: None,
            features: &[],
            states,
        },
        document,
    )
}

fn project_with_evidence(
    ir: &mut Fixture,
    history: Evidence<'_>,
    document: Vec<UnknownRecord>,
) -> (Vec<LossNote>, Vec<(u32, UnknownRecord)>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(root);
    let mut losses = Vec::new();
    let reads = super::super::Reads {
        nodes: Nodes {
            nodes: &ir.nodes,
            operations: &ir.operations,
        },
        ..super::super::Reads::EMPTY
    };
    super::super::project(
        &ctx,
        &mut ir.ir,
        super::super::Inventories {
            features: &crate::feature::FeatureInventory::default(),
            spatial: &crate::sketch::spatial::Inventory::default(),
        },
        super::super::ParameterRecords::default(),
        reads,
        &std::collections::BTreeMap::new(),
        &mut losses,
    )
    .expect("projection");
    fidelity
        .attach_native_unknown_records(&mut ir.ir, "inventor", document, &ctx)
        .expect("document records");
    let mut retained = Vec::new();
    super::project(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        &mut ir.ir,
        history,
        &fidelity,
        &mut retained,
        &mut losses,
    )
    .expect("evaluations");
    (losses, retained)
}

/// The document that a CADIR write of `ir` reads back.
fn write(ir: &CadIr) -> CadIr {
    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer does not refuse");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    CadIr::from_json(std::str::from_utf8(&bytes).expect("utf-8")).expect("read back")
}

/// Whether the design feature `key` is a stored operation whose result is
/// body slot `slot`.
fn stores(ir: &CadIr, key: &str, slot: u32) -> bool {
    ir.design.features.iter().any(|feature| {
        feature.id.as_str() == format!("inventor:design:feature#{key}")
            && matches!(&feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Stored { bodies: Some(bodies), .. }
                    if bodies == &[body(slot).id])
    })
}

/// The id of the evaluation of history state `ordinal`, and of the native
/// record of the state.
fn ids(ordinal: u32) -> (String, String) {
    (
        format!("inventor:design:evaluation#{ordinal}"),
        format!("inventor:history:state#{ordinal}"),
    )
}

/// The state entering a Split is the state after the nearest earlier feature
/// with a state, based on the current state. The evaluation names the
/// native record of the history state, and a CADIR write keeps it.
#[test]
fn the_state_before_a_split_is_an_evaluation() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let losses = project_part(&mut ir, &bodies, &states());
    assert!(losses.is_empty(), "{losses:?}");
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation: {:?}", ir.design.evaluations);
    };
    let after = |key: &str| {
        Position::After(Member::Feature(
            FeatureId::mint(format!("inventor:design:feature#{key}")).expect("id"),
        ))
    };
    assert_eq!(evaluation.of, Evaluated::State(after("a")));
    let (id, native) = ids(0);
    assert_eq!(evaluation.id.as_str(), id);
    assert_eq!(
        evaluation
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(native.as_str())
    );
    let records = &ir
        .native
        .namespace_any("inventor")
        .expect("inventor namespace")
        .arenas()
        .iter()
        .find(|(name, _)| name.as_str() == HISTORY_STATES)
        .expect("history states")
        .1;
    let [record] = records.as_slice() else {
        panic!("one history state: {records:?}");
    };
    assert_eq!(record.id(), native);
    let fields = record.fields().expect("fields");
    assert_eq!(
        (&fields["ordinal"], &fields["identifier"]),
        (&cadmpeg_core::json!(0), &cadmpeg_core::json!(12))
    );
    let content = evaluation.content.as_ref().expect("content");
    assert_eq!(content.base, StateBase::Current(after("s")));
    assert_eq!(content.delta.records.bodies, vec![body(9)]);
    assert_eq!(content.delta.removed, vec![RecordRef::Body(body(7).id)]);
    assert!(
        super::super::validate_states(&ir, &DecodePolicy::service().limits).is_empty(),
        "the evaluation resolves"
    );
    let read = write(&ir);
    assert_eq!(read.design.evaluations, ir.design.evaluations);
}

/// The state after the last feature is the current state, so it has no
/// evaluation. Where the decoded state differs from the current geometry,
/// the decode charges its history body.
#[test]
fn a_current_state_that_differs_from_the_current_geometry_is_charged() {
    let bodies = [history_body("base", 0, false, 9)];
    let mut ir = part(vec![extrude("a", 0), extrude("base", 1)]);
    let losses = project_part(&mut ir, &bodies, &states());
    assert!(ir.design.evaluations.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code.local_code(),
        InventorLossCode::FeatureHistoryStateUnplaced.code()
    );
    assert!(
        loss.message
            .ends_with("the state differs from the current geometry."),
        "{}",
        loss.message
    );
    assert!(
        loss.message.contains(bodies[0].id.as_str()),
        "{}",
        loss.message
    );
}

/// The native history-state record that the current state names.
fn current_state_record(ir: &CadIr) -> Option<&str> {
    ir.design.scopes[0].current[0]
        .native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
}

/// The ordinals of the native history-state records of `ir`.
fn history_states(ir: &CadIr) -> Vec<String> {
    ir.native
        .namespace_any("inventor")
        .into_iter()
        .flat_map(cadmpeg_ir::NativeNamespace::arenas)
        .filter(|(name, _)| name.as_str() == HISTORY_STATES)
        .flat_map(|(_, records)| records.iter().map(|record| record.id().to_owned()))
        .collect()
}

/// A Base feature whose state is the current geometry record for record
/// holds the current state: the current state names the native record of
/// the history state, and a CADIR write keeps that name.
#[test]
fn a_base_state_the_current_geometry_holds_is_the_current_state() {
    let bodies = [history_body("base", 0, false, 7)];
    let mut ir = part(vec![extrude("a", 0), stored("base", 1)]);
    let states = BTreeMap::from([(0, state(vec![body(7)]))]);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &bodies,
            active: Some(StateRef {
                ordinal: 0,
                state_id: 12,
            }),
            features: &[],
            states: &states,
        },
        Vec::new(),
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert!(ir.design.evaluations.is_empty());
    let native = ids(0).1;
    assert_eq!(current_state_record(&ir), Some(native.as_str()));
    assert_eq!(history_states(&ir), [native]);
    let read = write(&ir);
    assert_eq!(read.design.scopes, ir.design.scopes);
}

/// A Split rolled back to the end of part enters the current state, so the
/// current state holds its history body as it holds a Base's.
#[test]
fn a_rolled_back_split_enters_the_current_state() {
    let mut split = split("s", 1);
    split.node.below_end = true;
    let bodies = [history_body("s", 0, true, 7)];
    let mut ir = part(vec![extrude("a", 0), split]);
    let states = BTreeMap::from([(0, state(vec![body(7)]))]);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &bodies,
            active: Some(StateRef {
                ordinal: 0,
                state_id: 12,
            }),
            features: &[
                bound_history("a", "extrude", 0, None),
                bound_history("s", "split_body", 1, Some(7)),
            ],
            states: &states,
        },
        Vec::new(),
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert!(ir.design.evaluations.is_empty());
    assert_eq!(current_state_record(&ir), Some(ids(0).1.as_str()));
}

/// A Base feature followed only by sketches holds the current state, so
/// its state has no evaluation and the feature names its history body as its
/// result.
#[test]
fn a_base_followed_only_by_sketches_holds_the_current_state() {
    let bodies = [history_body("base", 0, false, 7)];
    let mut ir = part(vec![extrude("a", 0), stored("base", 1), sketch("k", 2)]);
    let states = BTreeMap::from([(0, state(vec![body(7)]))]);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &bodies,
            active: Some(StateRef {
                ordinal: 0,
                state_id: 12,
            }),
            features: &[],
            states: &states,
        },
        Vec::new(),
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert!(ir.design.evaluations.is_empty());
    assert!(stores(&ir, "base", 7));
}

/// A Base that holds the current state names its result body only where the
/// active state is the state of its history body.
#[test]
fn a_base_whose_state_is_not_the_active_state_names_no_result() {
    for active in [
        None,
        Some(StateRef {
            ordinal: 1,
            state_id: 13,
        }),
    ] {
        let bodies = [history_body("base", 0, false, 7)];
        let mut ir = part(vec![extrude("a", 0), stored("base", 1)]);
        let states = BTreeMap::from([(0, state(vec![body(7)]))]);
        let (losses, _) = project_with_evidence(
            &mut ir,
            Evidence {
                bodies: &bodies,
                active,
                features: &[bound_history("base", "base", 0, None)],
                states: &states,
            },
            Vec::new(),
        );
        assert_unnamed(
            &losses,
            "the operation of its feature does not name it as its result",
        );
        assert!(!stores(&ir, "base", 7));
    }
}

/// The one loss of `losses` states the history body in part because of
/// `cut`.
fn assert_unnamed(losses: &[LossNote], cut: &str) {
    let [loss] = losses else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code.local_code(),
        InventorLossCode::FeatureHistoryBodyUnnamed.code()
    );
    assert!(
        loss.message
            .ends_with(&format!("is stated in part: {cut}.")),
        "{}",
        loss.message
    );
}

/// An evaluation states the body of an operation that cannot name it, so the
/// decode charges the feature's link to the body.
#[test]
fn a_body_that_its_operation_cannot_name_is_charged() {
    for (consumed, features, cut) in [
        (
            false,
            vec![extrude("a", 0), extrude("b", 1)],
            "the operation of its feature does not name it as its result",
        ),
        (
            true,
            vec![extrude("x", 0), extrude("a", 1)],
            "the operation of its feature does not name it as its input",
        ),
    ] {
        let bodies = [history_body("a", 0, consumed, 9)];
        let mut ir = part(features);
        let losses = project_part(&mut ir, &bodies, &states());
        assert_eq!(ir.design.evaluations.len(), 1);
        assert_unnamed(&losses, cut);
    }
}

/// A Split at the current position whose state is not the active state
/// leaves the identifier of the state in no record, unless the history state
/// of a feature holds it.
#[test]
fn a_held_split_without_an_active_state_is_charged_its_identifier() {
    let mut rolled_back = split("s", 1);
    rolled_back.node.below_end = true;
    let bodies = [history_body("s", 0, true, 7)];
    let mut ir = part(vec![extrude("a", 0), rolled_back.clone()]);
    let states = BTreeMap::from([(0, state(vec![body(7)]))]);
    let losses = project_part(&mut ir, &bodies, &states);
    assert_unnamed(&losses, "no record holds its state identifier 12");

    let mut ir = part(vec![extrude("a", 0), rolled_back]);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &bodies,
            active: None,
            features: &[bound_history("a", "extrude", 0, None)],
            states: &states,
        },
        Vec::new(),
    );
    assert!(losses.is_empty(), "{losses:?}");
}

/// A decoded state whose surface names spline record 20.
fn spline_state() -> StateRecords {
    let mut state = state(vec![body(9)]);
    state.geometry.surfaces = vec![json::from_value(cadmpeg_core::json!({
        "id": "inventor:brep:entity#20",
        "geometry": {"kind": "solved", "value": {"kind": "unknown", "record": "inventor:brep:spline#20"}},
    }))
    .expect("surface")];
    state
}

fn spline(bytes: &[u8]) -> UnknownRecord {
    UnknownRecord::retained(
        cadmpeg_ir::ids::UnknownId::mint("inventor:brep:spline#20").expect("id"),
        0,
        bytes.to_vec(),
        Vec::new(),
    )
}

#[test]
fn a_base_at_the_current_position_cannot_share_different_spline_bytes() {
    use cadmpeg_ir::ids::{FaceId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Face, FaceLoops, Region, Sense, Shell};

    let bodies = [history_body("base", 0, false, 7)];
    let mut ir = part(vec![extrude("a", 0), extrude("base", 1)]);
    let mut state = spline_state();
    let geometry = &mut state.geometry;
    geometry.bodies = ir.geometry.bodies.clone();
    let region = RegionId::mint("inventor:brep:entity#8").expect("region");
    let shell = ShellId::mint("inventor:brep:entity#9").expect("shell");
    geometry
        .regions
        .push(Region::new(region.clone(), body(7).id, vec![shell.clone()]));
    geometry.shells.push(Shell::new(shell.clone(), region));
    geometry.faces.push(Face {
        id: FaceId::mint("inventor:brep:entity#10").expect("face"),
        shell,
        surface: geometry.surfaces[0].id.clone(),
        sense: Sense::Forward,
        loops: FaceLoops::Unspecified { loops: Vec::new() },
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry = geometry.clone();
    state.unknowns = vec![spline(&[4, 5, 6])];
    let (losses, retained) = project_over(
        &mut ir,
        &bodies,
        &BTreeMap::from([(0, state)]),
        vec![spline(&[1, 2, 3])],
    );
    assert_eq!(current_state_record(&ir), None);
    assert!(ir.design.evaluations.is_empty());
    assert!(retained.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert!(loss.message.contains("in history state 0"));
    assert!(loss.message.contains("inventor:brep:spline#20 differs"));
}

#[test]
fn a_state_reports_an_unavailable_byte_image_without_claiming_a_difference() {
    let bodies = [history_body("a", 0, false, 9)];
    let mut ir = part(vec![extrude("a", 0), extrude("b", 1)]);
    let bytes = spline(&[1, 2, 3]);
    let unavailable = UnknownRecord::unavailable(
        bytes.id().clone(),
        0,
        3,
        "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81",
        Vec::new(),
    );
    let mut state = spline_state();
    state.unknowns = vec![bytes];
    let (losses, retained) = project_over(
        &mut ir,
        &bodies,
        &BTreeMap::from([(0, state)]),
        vec![unavailable],
    );
    assert!(ir.design.evaluations.is_empty());
    assert!(retained.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert!(loss
        .message
        .contains("inventor:brep:spline#20 cannot be compared without both byte images"));
}

/// The findings of a validation of `ir` that a resolved state references a
/// record that it does not hold.
fn unclosed(ir: &CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.message.contains("which the state does not hold"))
        .map(|finding| finding.message)
        .collect()
}

/// A decoded state whose surface names an undecoded record of the state
/// closes once the document holds that record: the decode states the
/// evaluation and retains the record.
#[test]
fn a_state_closes_through_its_undecoded_records() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let mut state = spline_state();
    state.unknowns = vec![spline(&[1, 2, 3])];
    state
        .provenance
        .push(cadmpeg_asm::brep::annotations::AnnotationRecord {
            id: cadmpeg_ir::ids::Identity::new("inventor:brep:spline#20").expect("id"),
            stream: "RSeStorage/Bfixture:record:3".to_owned(),
            offset: 0,
            tag: cadmpeg_asm::brep::annotations::AnnotationTag::Record("spline".to_owned()),
            derived_fields: Vec::new(),
        });
    let states = BTreeMap::from([(0, state)]);
    let (losses, retained) = project_retaining(&mut ir, &bodies, &states);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(ir.design.evaluations.len(), 1);
    assert_eq!(retained, vec![(0, spline(&[1, 2, 3]))]);
    assert!(
        !unclosed(&ir).is_empty(),
        "the state is open without the record"
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(root);
    crate::decode::retain_history_unknowns(&ctx, &mut ir, &mut fidelity, &states, retained)
        .expect("retain");
    let record = fidelity
        .retained_record("inventor:brep:spline#20")
        .expect("record");
    assert_eq!(record.data(), Some([1, 2, 3].as_slice()));
    assert_eq!(record.stream(), "inventor:RSeStorage/Bfixture:record:3");
    assert_eq!(record.offset(), 0);
    assert!(unclosed(&ir).is_empty(), "{:?}", unclosed(&ir));
}

/// Two states that name one undecoded record with other bytes cannot both
/// close through the one record the document holds: the later state is
/// stated, and the earlier one is charged.
#[test]
fn an_undecoded_record_that_a_later_state_holds_with_other_bytes_is_charged() {
    let mut later = spline_state();
    later.geometry.bodies.push(body(11));
    later.unknowns = vec![spline(&[1, 2, 3])];
    let mut earlier = spline_state();
    earlier.unknowns = vec![spline(&[4, 5, 6])];
    let mut second = history_body("b", 1, false, 11);
    second.id = Identity::new("inventor:history-body:nest#h0001").expect("id");
    let bodies = [history_body("a", 0, false, 9), second];
    let mut ir = part(vec![stored("a", 0), stored("b", 1), extrude("c", 2)]);
    let (losses, retained) = project_retaining(
        &mut ir,
        &bodies,
        &BTreeMap::from([(0, earlier), (1, later)]),
    );
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one evaluation: {:?}", ir.design.evaluations);
    };
    assert_eq!(evaluation.id.as_str(), ids(1).0);
    assert_eq!(retained, vec![(1, spline(&[1, 2, 3]))]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert!(
        loss.message.ends_with(
            "its undecoded record inventor:brep:spline#20 differs from the document's record of that id."
        ),
        "{}",
        loss.message
    );
}

/// A state whose own undecoded record differs from the document's record
/// of that id cannot read its own record, so the decode charges its
/// history body, names the state and the record, and keeps the document's
/// record.
#[test]
fn a_state_record_that_differs_from_the_document_record_of_its_id_is_charged() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let mut state = spline_state();
    state.unknowns = vec![spline(&[4, 5, 6])];
    let (losses, retained) = project_over(
        &mut ir,
        &bodies,
        &BTreeMap::from([(0, state)]),
        vec![spline(&[1, 2, 3])],
    );
    assert!(ir.design.evaluations.is_empty());
    assert!(retained.is_empty(), "{retained:?}");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert!(
        loss.message.contains("in history state 0")
            && loss.message.ends_with(
                "its undecoded record inventor:brep:spline#20 differs from the document's record of that id."
            ),
        "{}",
        loss.message
    );
}

/// A state whose own undecoded record holds the bytes of the document's
/// record of that id shares the document's record.
#[test]
fn a_state_record_equal_to_the_document_record_of_its_id_is_shared() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let mut state = spline_state();
    state.unknowns = vec![spline(&[1, 2, 3])];
    let (losses, retained) = project_over(
        &mut ir,
        &bodies,
        &BTreeMap::from([(0, state)]),
        vec![spline(&[1, 2, 3])],
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(ir.design.evaluations.len(), 1);
    assert!(retained.is_empty(), "{retained:?}");
    assert!(unclosed(&ir).is_empty(), "{:?}", unclosed(&ir));
}

/// A decoded state whose surface names a record that neither the state nor
/// the document holds does not close, so the decode charges its history
/// body in place of an evaluation.
#[test]
fn a_state_that_names_a_record_it_does_not_hold_is_charged() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let states = BTreeMap::from([(0, spline_state())]);
    let losses = project_part(&mut ir, &bodies, &states);
    assert!(ir.design.evaluations.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert!(
        loss.message
            .ends_with("the state names a record that it does not hold."),
        "{}",
        loss.message
    );
}

/// Two states chain back: the earlier is based on the later, and the later
/// on the current state.
#[test]
fn earlier_states_are_based_on_later_ones() {
    let bodies = [
        history_body("a", 0, false, 9),
        history_body("b", 1, false, 11),
    ];
    let states = BTreeMap::from([
        (0, state(vec![body(9)])),
        (1, state(vec![body(9), body(11)])),
    ]);
    let mut ir = part(vec![stored("a", 0), stored("b", 1), extrude("c", 2)]);
    let losses = project_part(&mut ir, &bodies, &states);
    assert!(losses.is_empty(), "{losses:?}");
    let [first, second] = ir.design.evaluations.as_slice() else {
        panic!("two evaluations: {:?}", ir.design.evaluations);
    };
    let first = first.content.as_ref().expect("content");
    assert_eq!(first.base, StateBase::Evaluation(second.id.clone()));
    assert!(first.delta.records.bodies.is_empty());
    assert_eq!(first.delta.removed, vec![RecordRef::Body(body(11).id)]);
    assert!(
        super::super::validate_states(&ir, &DecodePolicy::service().limits).is_empty(),
        "the chain resolves"
    );
    assert!(stores(&ir, "a", 9) && stores(&ir, "b", 11));
}

/// Two positions whose states are one history state take two evaluations
/// with distinct ids that name the one native record of the state.
#[test]
fn two_evaluations_of_one_history_state_take_distinct_ids() {
    let mut consumed = history_body("c", 0, true, 9);
    consumed.id = Identity::new("inventor:history-body:nest#h0000-split").expect("id");
    let bodies = [history_body("a", 0, false, 9), consumed];
    let mut ir = part(vec![stored("a", 0), extrude("b", 1), split("c", 2)]);
    let losses = project_part(&mut ir, &bodies, &states());
    assert!(losses.is_empty(), "{losses:?}");
    let (id, native) = ids(0);
    let mut minted = ir
        .design
        .evaluations
        .iter()
        .map(|evaluation| {
            (
                evaluation.id.as_str().to_owned(),
                evaluation.native_ref.clone(),
            )
        })
        .collect::<Vec<_>>();
    minted.sort();
    assert_eq!(
        minted,
        [
            (
                id.clone(),
                cadmpeg_ir::native::native_record_id(native.clone())
            ),
            (
                format!("{id}-1"),
                cadmpeg_ir::native::native_record_id(native)
            ),
        ]
    );
}

#[test]
fn a_consumed_base_names_its_result_in_the_earlier_two_body_state() {
    let bodies = [history_body("base", 4, false, 7)];
    let states = BTreeMap::from([(4, state(vec![body(7), body(8)]))]);
    let mut ir = part(vec![stored("base", 0), split("s", 1)]);
    ir.geometry.bodies = vec![body(8)];
    ir.model.product_definitions[0].bodies = vec![body(8).id];

    assert!(project_part(&mut ir, &bodies, &states).is_empty());
    let read = write(&ir);
    assert!(stores(&read, "base", 7));
    let evaluation = &read.design.evaluations[0];
    let resolved = read
        .resolved_evaluation_state(&evaluation.id, &DecodePolicy::service().limits)
        .expect("state resolves");
    let mut bodies = resolved.records().bodies.clone();
    bodies.sort_by(|left, right| left.id.cmp(&right.id));
    assert_eq!(bodies, vec![body(7), body(8)]);
}

#[test]
fn the_active_state_is_named_without_a_history_body() {
    let cap = crate::feature::history_bodies::MAX_HISTORY_BODIES;
    let mut features = (0..=cap)
        .map(|ordinal| {
            stored(
                &format!("base{ordinal}"),
                u64::try_from(ordinal).expect("ordinal"),
            )
        })
        .collect::<Vec<_>>();
    let final_base = features.last_mut().expect("final Base");
    let Some(Operation::Stored { bodies, .. }) = &mut final_base.operation else {
        panic!("stored")
    };
    bodies.push(body(7).id);
    let mut ir = part(features);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &[],
            active: Some(StateRef {
                ordinal: u32::try_from(cap + 1).expect("ordinal"),
                state_id: 33,
            }),
            features: &[],
            states: &BTreeMap::new(),
        },
        Vec::new(),
    );
    assert!(losses.is_empty());
    let read = write(&ir);
    assert_eq!(
        current_state_record(&read),
        Some(ids(u32::try_from(cap + 1).expect("ordinal")).1.as_str())
    );
    let native = read.native.namespace_any("inventor").expect("namespace");
    let records = native
        .arenas()
        .iter()
        .find(|(name, _)| name.as_str() == HISTORY_STATES)
        .expect("state arena");
    let [record] = records.1.as_slice() else {
        panic!("one state");
    };
    assert_eq!(
        record.fields().expect("record fields")["identifier"],
        cadmpeg_core::json!(33)
    );
    assert!(read.design.evaluations.is_empty());
}

#[test]
fn a_split_cannot_enter_a_state_older_than_its_predecessors_bound_result() {
    let bodies = [history_body("s", 0, true, 9)];
    let mut ir = part(vec![extrude("a", 0), sketch("k", 1), split("s", 2)]);
    let (losses, _) = project_with_evidence(
        &mut ir,
        Evidence {
            bodies: &bodies,
            active: None,
            features: &[
                bound_history("a", "extrude", 1, None),
                bound_history("s", "split_body", 1, Some(9)),
            ],
            states: &states(),
        },
        Vec::new(),
    );
    assert!(ir.design.evaluations.is_empty());
    assert!(losses.iter().any(|loss| loss
        .message
        .contains("ordinal conflicts with its timeline boundary")));
}

#[test]
fn absent_stored_result_key_charges_the_sole_body_assumption() {
    let mut body = history_body("result", 0, false, 9);
    body.role = Role::Result;
    body.result_key_absent = true;
    let mut losses = Vec::new();
    charge_unnamed(&body, true, true, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureResultBodyAssumed.kind()
    );
    assert!(losses[0]
        .message
        .contains("The stored result key is absent from the state; the sole body is assumed."));
}

#[test]
fn a_stated_result_body_is_not_charged_as_assumed() {
    let held = |stated: bool| HeldBody {
        id: Identity::new("inventor:history-body:nest#h0000").expect("id"),
        feature: FeatureId::mint("inventor:design:feature#f").expect("id"),
        role: Role::Result,
        slot: body(7).id,
        ordinal: 1,
        identifier: 12,
        result_key_absent: false,
        stated,
    };
    let mut losses = Vec::new();
    charge_unnamed(&held(false), true, true, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        InventorLossCode::FeatureResultBodyAssumed.note("").code
    );
    let mut losses = Vec::new();
    charge_unnamed(&held(true), true, true, &mut losses);
    assert!(losses.is_empty(), "{losses:?}");
}
