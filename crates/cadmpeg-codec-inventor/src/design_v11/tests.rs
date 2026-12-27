// SPDX-License-Identifier: Apache-2.0
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::test_support::design_node;
use crate::test_support::root_part_ir;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_test_support::ids::mint;

use super::*;

pub(super) mod body_results;
pub(super) mod section_features;

fn feature(key: &str, ordinal: u64) -> Node {
    Node {
        record: format!("inventor:pmdc:sketch#{key}"),
        kind: NodeKind::Sketch,
        ..design_node(key, ordinal)
    }
}

fn property(feature: &mut Node, key: &str, value: &str) {
    match (key, value) {
        ("end_of_part", "below") => {
            feature.below_end = true;
            feature.suppressed = Some(false);
        }
        ("suppressed", "true") => feature.suppressed = Some(true),
        ("history", "flat_pattern") => feature.flat_pattern = true,
        _ => panic!("unexpected node property"),
    }
}

struct Fixture {
    ir: CadIr,
    nodes: Vec<Node>,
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

fn part(nodes: Vec<Node>) -> Fixture {
    Fixture {
        ir: root_part_ir(),
        nodes,
    }
}

fn project_part(ir: &mut Fixture) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = Reads {
        nodes: Nodes {
            nodes: &ir.nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    project_history(&ctx, &mut ir.ir, reads, false, &mut Vec::new()).expect("projection");
    place_current_bodies(&mut ir.ir);
}

fn timeline(ir: &CadIr) -> (&Vec<Member>, Option<&Rollback>) {
    let root = &ir.design.scopes[0].roots[0];
    let Container::Ordered {
        members,
        rollback,
        kind: OrderedKind::Timeline,
        ..
    } = ir
        .design
        .containers
        .iter()
        .find(|c| c.id() == root)
        .expect("root")
    else {
        panic!("timeline")
    };
    (members, rollback.as_ref())
}

#[test]
fn browser_order_and_identity_survive_arena_sorting() {
    let a = feature("a", 2);
    let z = feature("z", 1);
    let mut ir = part(vec![a.clone(), z.clone()]);
    let original = ir.model.clone();
    project_part(&mut ir);
    assert_eq!(
        timeline(&ir).0,
        &[Member::Feature(z.id.clone()), Member::Feature(a.id.clone())]
    );
    assert_eq!(ir.design.features[0].id, a.id);
    assert_eq!(ir.design.features[0].name, a.name);
    assert_eq!(
        ir.design.features[0]
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(a.record.as_str())
    );
    assert_eq!(ir.model, original);
    let mut repeated = part(vec![z, a]);
    project_part(&mut repeated);
    assert_eq!(ir.design, repeated.design);
}

#[test]
fn rollback_uses_the_first_member_below_end_of_part() {
    for below in 0..=3 {
        let mut features = (0..3)
            .map(|i| feature(&i.to_string(), i))
            .collect::<Vec<_>>();
        for feature in features.iter_mut().skip(below) {
            feature.suppressed = Some(true);
            property(feature, "end_of_part", "below");
        }
        let mut ir = part(features.clone());
        project_part(&mut ir);
        let expected = features.get(below).map_or(Rollback::End, |f| {
            Rollback::Before(Member::Feature(f.id.clone()))
        });
        assert_eq!(timeline(&ir).1, Some(&expected));
        let expected_at = below.checked_sub(1).map_or_else(
            || Position::Start(ir.design.scopes[0].roots[0].clone()),
            |i| Position::After(Member::Feature(features[i].id.clone())),
        );
        assert_eq!(ir.design.scopes[0].current[0].at, expected_at);
        assert!(ir
            .design
            .features
            .iter()
            .all(|f| f.suppressed == Some(Dimension::Literal(false))));
    }
}

#[test]
fn flat_pattern_states_operation_and_reports_unresolved_definition() {
    let folded = feature("folded", 1);
    let mut definition = feature("definition", 2);
    definition.kind = NodeKind::Feature("FlatPatternDefinition".into());
    definition.flat_pattern = true;
    let mut model = feature("flat-model", 3);
    model.kind = NodeKind::FlatPattern;
    model.flat_pattern = true;
    let mut detail = feature("flat-detail", 4);
    detail.flat_pattern = true;
    let mut ir = part(vec![
        folded.clone(),
        definition.clone(),
        model.clone(),
        detail.clone(),
    ]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = Reads {
        nodes: Nodes {
            nodes: &ir.nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    let mut losses = Vec::new();
    project_history(&ctx, &mut ir.ir, reads, false, &mut losses).expect("projection");
    let operation = |id: &FeatureId| {
        &ir.design
            .features
            .iter()
            .find(|f| &f.id == id)
            .expect("feature")
            .definition
            .operation
    };
    assert!(
        matches!(operation(&model.id), FeatureOperation::SheetMetal(op)
        if matches!(op.kind, SheetMetalKind::FlatPattern { fixed: None }))
    );
    assert!(
        matches!(operation(&definition.id), FeatureOperation::SheetMetal(op)
        if matches!(op.kind, SheetMetalKind::FlatPattern { fixed: None }))
    );
    assert!(matches!(
        operation(&detail.id),
        FeatureOperation::Unresolved { .. }
    ));
    assert_eq!(timeline(&ir).0, &[Member::Feature(folded.id.clone())]);
    let flat = ir
        .design
        .containers
        .iter()
        .find(|c| c.id().as_str() == "inventor:document:timeline#flat-pattern")
        .expect("flat timeline");
    assert!(
        matches!(flat, Container::Ordered { members, .. } if members == &vec![
            Member::Feature(definition.id), Member::Feature(model.id), Member::Feature(detail.id)
        ])
    );
    assert_eq!(ir.design.scopes[0].current.len(), 1);
    assert_eq!(
        ir.design.scopes[0].current[0].at,
        Position::After(Member::Feature(folded.id))
    );
    for code in [
        InventorLossCode::FeatureFlatPatternFixedFaceUnstated,
        InventorLossCode::FeatureFlatPatternDefinitionAssumed,
    ] {
        assert!(losses
            .iter()
            .any(|loss| loss.code == code.note(String::new()).code));
    }
    assert_eq!(losses.len(), 2);
    assert!(ir
        .nodes
        .iter()
        .find(|node| matches!(node.kind, NodeKind::FlatPattern))
        .expect("model node")
        .native(&crate::feature::operation::NO_OPERATIONS)
        .is_none());
}

fn extrude(key: &str, ordinal: u64) -> Node {
    let mut extrude = feature(key, ordinal);
    extrude.kind = NodeKind::Feature("InventorFeature".to_owned());
    extrude
}

fn with_bodies(mut ir: Fixture) -> Fixture {
    for key in ["b", "a", "other"] {
        ir.geometry.bodies.push(
            json::from_value(
                cadmpeg_core::json!({"id":format!("inventor:brep:body#{key}"),"kind":"solid"}),
            )
            .expect("body"),
        );
    }
    ir.model.product_definitions[0].bodies = ir.geometry.bodies[..2]
        .iter()
        .map(|b| b.id.clone())
        .collect();
    ir
}

fn owned(ir: &CadIr) -> Vec<cadmpeg_ir::ids::BodyId> {
    let mut owned = ir.model.product_definitions[0].bodies.clone();
    owned.sort();
    owned
}

#[test]
fn a_state_changing_member_produces_every_owned_body() {
    let mut ir = with_bodies(part(vec![feature("sketch", 0), extrude("extrude", 1)]));
    project_part(&mut ir);
    let scope = &ir.design.scopes[0];
    assert_eq!(scope.current[0].bodies, owned(&ir));
    assert!(scope.unproduced.is_empty());
    assert_eq!(unproduced_bodies(&ir), 0);
}

#[test]
fn members_after_the_rollback_or_suppressed_produce_no_current_body() {
    let mut below = extrude("below", 1);
    property(&mut below, "end_of_part", "below");
    let mut suppressed = extrude("suppressed", 1);
    property(&mut suppressed, "suppressed", "true");
    for second in [below, suppressed] {
        let mut ir = with_bodies(part(vec![feature("sketch", 0), second]));
        project_part(&mut ir);
        let scope = &ir.design.scopes[0];
        assert!(scope.current[0].bodies.is_empty());
        assert_eq!(scope.unproduced.len(), 2);
    }
}

#[test]
fn current_body_membership_survives_geometry_arena_sorting() {
    let mut ir = part(vec![feature("producer", 0)]);
    for name in ["b", "a"] {
        let body: cadmpeg_ir::topology::Body = json::from_value(cadmpeg_core::json!({
            "id":format!("inventor:brep:body#{name}"), "kind":"solid"
        }))
        .expect("body");
        ir.model.product_definitions[0].bodies.push(body.id.clone());
        ir.geometry.bodies.push(body);
    }
    ir.nodes[0].kind = NodeKind::Feature("Base".to_owned());
    project_part(&mut ir);
    let original = ir.design.clone();
    assert_eq!(
        original.scopes[0].current[0].bodies,
        [
            mint::<cadmpeg_ir::ids::BodyId>("inventor:brep:body#a"),
            mint::<cadmpeg_ir::ids::BodyId>("inventor:brep:body#b"),
        ]
    );
    ir.geometry.finalize();
    ir.design = cadmpeg_ir::document::Design::default();
    project_part(&mut ir);
    assert_eq!(ir.design, original);
}

fn state_findings(ir: &CadIr) -> usize {
    validate_states(ir, &DecodePolicy::service().limits).len()
}

#[test]
fn state_validation_rejects_an_extent_with_another_owner() {
    let mut ir = with_bodies(part(vec![feature("sketch", 0), extrude("extrude", 1)]));
    project_part(&mut ir);
    let other = ir.geometry.bodies[2].id.clone();
    let mut definition = ir.model.product_definitions[0].clone();
    definition.id =
        mint::<cadmpeg_ir::ids::ProductDefinitionId>("inventor:product:definition#other");
    definition.bodies = vec![other.clone()];
    definition.occurrences = Vec::default();
    ir.model.product_definitions.push(definition);
    ir.design.scopes[0].current[0].bodies.push(other);
    assert_eq!(state_findings(&ir), 1);
}

#[test]
fn state_validation_rejects_an_unresolved_evaluation() {
    let mut ir = with_bodies(part(vec![feature("sketch", 0), extrude("extrude", 1)]));
    project_part(&mut ir);
    let id = mint::<cadmpeg_ir::design::ids::EvaluationId>("inventor:test:evaluation#a");
    let scope = ir.design.scopes[0].definition.clone();
    ir.design
        .evaluations
        .push(cadmpeg_ir::design::evaluation::Evaluation {
            id: id.clone(),
            scope,
            configuration: None,
            of: cadmpeg_ir::design::refs::Evaluated::State(Position::After(Member::Feature(
                mint::<FeatureId>("inventor:design:feature#extrude"),
            ))),
            status: EvaluationStatus::Current,
            content: Some(cadmpeg_ir::design::evaluation::StateContent {
                base: cadmpeg_ir::design::evaluation::StateBase::Evaluation(id),
                delta: cadmpeg_ir::design::evaluation::StateDelta::default(),
            }),
            native_ref: None,
        });
    assert_eq!(state_findings(&ir), 1);
}

#[test]
fn reports_feature_output_only_when_no_design_state_names_it() {
    use cadmpeg_ir::design::feature::StoredOrigin;
    use cadmpeg_ir::ids::BodyId;
    use std::collections::{BTreeMap, HashMap};
    let node = feature("output", 1);
    let mut ir = part(vec![node.clone()]);
    project_part(&mut ir);
    let body = mint::<BodyId>("inventor:model:body#result");
    let wrapper = "inventor:native:body#result";
    let result = crate::feature::result::FeatureResult {
        output_of: node.id.clone(),
        bodies: vec![cadmpeg_core::text::NonBlankString::new(wrapper.to_owned()).unwrap()],
        edges: Vec::new(),
        native_ref: wrapper.to_owned(),
    };
    ir.ir
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("pm_dc_feature_properties"),
            vec![cadmpeg_ir::native::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new(wrapper).expect("native id"),
                serde_json::Map::new(),
            )
            .expect("native record")],
        );
    let bodies = HashMap::from([(wrapper.to_owned(), body.clone())]);
    let reads = Reads {
        nodes: Nodes {
            nodes: &ir.nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    let mut losses = Vec::new();
    omissions::charge(
        (
            &cadmpeg_core::decode::ResourceLimits::default(),
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        ),
        &ir,
        reads,
        (std::slice::from_ref(&result), &bodies),
        &[],
        omissions::ResultKeys {
            history: &[],
            body_keys: &[],
            sole_part_key: None,
        },
        &mut losses,
    );
    let code = crate::loss::InventorLossCode::FeatureOutputNotStated
        .note("")
        .code;
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, code);
    assert!(losses[0].message.contains(body.as_str()));
    let mut stored = ir.ir.clone();
    let mut delta = cadmpeg_ir::design::evaluation::StateDelta::default();
    delta.records.bodies.push(cadmpeg_ir::topology::Body {
        id: body.clone(),
        kind: cadmpeg_ir::topology::BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let start = cadmpeg_ir::design::evaluation::Evaluation {
        id: mint("inventor:design:evaluation#start"),
        scope: ir.model.product_definitions[0].id.clone(),
        configuration: None,
        of: cadmpeg_ir::design::refs::Evaluated::State(Position::Start(mint(
            "inventor:design:container#timeline",
        ))),
        status: EvaluationStatus::Current,
        content: Some(cadmpeg_ir::design::evaluation::StateContent {
            base: cadmpeg_ir::design::evaluation::StateBase::Empty,
            delta,
        }),
        native_ref: None,
    };
    let mut after = start.clone();
    after.id = mint("inventor:design:evaluation#result");
    after.of = cadmpeg_ir::design::refs::Evaluated::State(Position::After(Member::Feature(
        node.id.clone(),
    )));
    after.content = Some(cadmpeg_ir::design::evaluation::StateContent {
        base: cadmpeg_ir::design::evaluation::StateBase::Evaluation(start.id.clone()),
        delta: cadmpeg_ir::design::evaluation::StateDelta::default(),
    });
    stored.design.evaluations.extend([start, after]);
    let held = crate::feature::history_bodies::HeldBody {
        id: mint("inventor:native:held#result"),
        feature: node.id.clone(),
        role: crate::feature::history_bodies::Role::Result,
        result_key_absent: false,
        slot: body.clone(),
        ordinal: 0,
        identifier: 0,
        stated: true,
    };
    for (max_state_chain_depth, unread) in [(2, 0), (1, 1)] {
        losses.clear();
        omissions::charge(
            (
                &cadmpeg_core::decode::ResourceLimits {
                    max_state_chain_depth,
                    ..cadmpeg_core::decode::ResourceLimits::default()
                },
                cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            ),
            &stored,
            reads,
            (std::slice::from_ref(&result), &bodies),
            std::slice::from_ref(&held),
            omissions::ResultKeys {
                history: &[],
                body_keys: &[],
                sole_part_key: None,
            },
            &mut losses,
        );
        assert_eq!(losses.len(), unread, "{max_state_chain_depth}");
    }
    ir.ir.design.features[0].definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![body]),
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    losses.clear();
    omissions::charge(
        (
            &cadmpeg_core::decode::ResourceLimits::default(),
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        ),
        &ir,
        reads,
        (std::slice::from_ref(&result), &bodies),
        &[],
        omissions::ResultKeys {
            history: &[],
            body_keys: &[],
            sole_part_key: None,
        },
        &mut losses,
    );
    assert!(losses.is_empty());
    let mut missing = result;
    missing
        .edges
        .push(cadmpeg_core::text::NonBlankString::new("edge-1").expect("edge"));
    omissions::charge(
        (
            &cadmpeg_core::decode::ResourceLimits::default(),
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        ),
        &ir,
        reads,
        (&[missing], &bodies),
        &[],
        omissions::ResultKeys {
            history: &[],
            body_keys: &[],
            sole_part_key: None,
        },
        &mut losses,
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, code);
    assert!(losses[0].message.contains(node.id.as_str()));
    assert!(losses[0].message.contains(wrapper));
    assert!(losses[0].message.contains("members"));
}

#[test]
fn a_work_item_datum_states_its_inputs_and_shown_state() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::construction::{FrameValue, PlaneValue};
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    let origin = || FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("origin");
    let plane = |key: &str, ordinal: u64| {
        let mut node = feature(key, ordinal);
        node.kind = NodeKind::WorkPlane(Some(PlaneValue {
            origin: origin(),
            normal: UnitVector3::Z_AXIS,
            x_axis: UnitVector3::X_AXIS,
        }));
        node
    };
    let input = plane("input", 1);
    let mut item = plane("item", 2);
    item.inputs = vec![input.id.clone()];
    item.shown = Some(true);
    let mut frame = feature("frame", 3);
    frame.kind = NodeKind::WorkFrame(Some(FrameValue {
        origin: origin(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }));
    frame.inputs = vec![input.id.clone()];
    frame.shown = Some(true);
    let mut ir = part(vec![input, item, frame]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut losses = Vec::new();
    let reads = Reads {
        nodes: Nodes {
            nodes: &ir.nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    project_history(&ctx, &mut ir.ir, reads, false, &mut losses).expect("projection");

    let operation = |key: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str().ends_with(&format!("#{key}")))
            .map(|feature| feature.definition.operation.clone())
            .expect("feature")
    };
    let shown_key = cadmpeg_ir::codec_name!("inventor:work_item_shown");

    let FeatureOperation::Datum(datum) = operation("item") else {
        panic!("datum")
    };
    let DatumElement::Plane(construction) = &datum.element else {
        panic!("plane")
    };
    assert_eq!(construction.inputs.len(), 1);
    assert_eq!(construction.inputs[0].role, None);
    assert!(construction.resolved.is_some());
    let Some(InputReference::Picks(selection)) = &construction.inputs[0].reference else {
        panic!("pick")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named picks")
    };
    let picks = members.as_slice();
    assert_eq!(picks.len(), 1);
    assert_eq!(
        picks[0].target,
        PickTarget::Datum {
            feature: mint::<FeatureId>("inventor:design:feature#input"),
            part: None,
        }
    );
    assert_eq!(
        datum.native_options.get(&shown_key),
        Some(&NativeOption::Bool(Dimension::Literal(true)))
    );

    let FeatureOperation::Datum(frame_datum) = operation("frame") else {
        panic!("datum")
    };
    let DatumElement::Frame(frame_construction) = &frame_datum.element else {
        panic!("frame")
    };
    assert!(frame_construction.inputs.is_empty());
    assert!(!frame_datum.native_options.contains_key(&shown_key));

    assert!(losses.is_empty());
}
