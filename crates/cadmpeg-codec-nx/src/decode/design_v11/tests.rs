// SPDX-License-Identifier: Apache-2.0
use crate::test_support::decode_prt;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::{Body, BodyKind};

use cadmpeg_test_support::losses::charged_kind;

use super::*;
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::{
    ArrangementRecord, BodyOperand, Operation, ParameterUse, SketchRecord,
};

pub(super) fn operation(key: &str, label: &str, definition: Definition) -> Operation {
    Operation {
        id: FeatureId::mint(format!("nx:feature-history:feature#{key}")).expect("id"),
        label: label.to_owned(),
        native_ref: format!("nx:feature-history:operation-label#{key}"),
        definition,
        state: None,
        outputs: Vec::new(),
        parents: Vec::new(),
        uses: Vec::new(),
        combined: crate::native::operation::CombinedResults::default(),
    }
}

pub(super) fn sketch(key: &str) -> Operation {
    let record = SketchRecord {
        id: SketchId::mint(format!("nx:feature-history:sketch#{key}")).expect("id"),
        name: None,
        plane: None,
        native_ref: format!("nx:feature-history:operation-label#{key}"),
        entities: Vec::new(),
        entities_unprojected: true,
        constraints: Vec::new(),
        constraint_list_decoded: false,
        unread_constraint_count: 0,
        frame: None,
    };
    operation(key, "SKETCH", Definition::Sketch(record))
}

fn native(key: &str, label: &str) -> Operation {
    let parameters = std::collections::BTreeMap::new();
    operation(key, label, Definition::Native { parameters })
}

pub(super) fn history(operations: Vec<Operation>) -> History {
    History {
        operations,
        ..History::default()
    }
}

#[test]
fn a_feature_states_the_suppression_of_its_operation() {
    let mut ir = CadIr::empty();
    let mut operations = vec![native("a", "A"), native("b", "B"), native("c", "C")];
    operations[0].state = Some(OperationState(0x12));
    operations[1].state = Some(OperationState(0x05));
    let losses = project_history(&mut ir, &history(operations));
    assert!(losses
        .iter()
        .any(|loss| loss.code == NxLossCode::FeatureSuppressionUnresolved.kind()));
    assert_eq!(
        charged_kind(&losses, &NxLossCode::FeatureStateOmitted.kind()),
        ["1 NX feature operation(s) failed or give a warning, and 1 follow the current feature. The decoder states neither."]
    );
    assert_eq!(
        ir.design
            .features
            .iter()
            .map(|feature| feature.suppressed.clone())
            .collect::<Vec<_>>(),
        [
            Some(Dimension::Literal(true)),
            Some(Dimension::Literal(false)),
            None
        ]
    );
}

fn stated_root(ir: &mut CadIr) -> (ProductDefinitionId, bool) {
    crate::test_support::with_decode_context(|ctx| root_definition(ctx, ir))
        .expect("root definition")
}

pub(super) fn project_history(ir: &mut CadIr, history: &History) -> Vec<LossNote> {
    let (definition, _) = stated_root(ir);
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let entities = history
            .operations
            .iter()
            .filter_map(|operation| match &operation.definition {
                Definition::Sketch(record) => Some(&record.entities),
                _ => None,
            })
            .flatten();
        let records = history
            .operations
            .iter()
            .map(|operation| operation.native_ref.as_str())
            .chain(
                history
                    .arrangements
                    .iter()
                    .map(|arrangement| arrangement.native_ref.as_str()),
            )
            .chain(entities.filter_map(|entity| entity.native_ref.as_deref()))
            .map(|id| json!({ "id": id }))
            .collect::<Vec<_>>();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(ctx, "history_records", &records)
            .expect("native records");
        project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
            ir,
            &definition,
            history,
            &mut losses,
        )
        .expect("projection");
    });
    losses
}

fn stated(operation: Operation) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    project_history(&mut ir, &history(vec![operation]));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
    ir
}

pub(super) fn arrangement(ordinal: u32, name: &str, active: bool) -> ArrangementRecord {
    ArrangementRecord {
        id: ArrangementId::mint(format!("nx:arrangements:arrangement#{ordinal}")).expect("id"),
        name: name.to_owned(),
        native_ref: format!("nx:arrangements:configuration#{ordinal}"),
        active_use: active.then(|| "nx:arrangements:attribute-use#0".to_owned()),
    }
}

fn body(key: &str) -> Body {
    Body::new(
        BodyId::mint(format!("nx:s0:body#{key}")).expect("id"),
        BodyKind::Solid,
    )
}

fn ir_with_bound_segment(bodies: Vec<Body>) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = bodies;
    crate::test_support::with_decode_context(|ctx| {
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx")).set_arena(ctx, "segment_body_bindings", &[json!({
            "id": "nx:segment-body-bindings:binding#1", "stream_link": "nx:segment-stream-links:link#1", "stream_ordinal": 0,
            "stream_kind": "partition", "body_object_index": 1, "body_alias_object_index": 2,
            "stream_role": 19, "source_offset": 0
        })]).unwrap();
    });
    ir
}

#[test]
fn segment_backed_input_without_operations_uses_expression_scope() {
    let mut ir = ir_with_bound_segment(vec![body("1")]);
    install_expressions(&mut ir, &[("1", "p1", "2", None)]);
    project_history(&mut ir, &History::default());
    assert_eq!(ir.design.scopes.len(), 1);
    assert_eq!(
        ir.design.scopes[0].unproduced,
        BTreeSet::from([body("1").id])
    );
    assert!(ir.design.scopes[0].current.is_empty());
    assert!(design_findings(&ir).is_empty());
}

#[test]
fn a_body_named_by_an_operation_is_not_unproduced() {
    let mut ir = ir_with_bound_segment(vec![body("1"), body("2")]);
    let mut operation = native("one", "BODY");
    operation.outputs.push(body("1").id);
    project_history(&mut ir, &history(vec![operation]));
    assert_eq!(
        ir.design.scopes[0].unproduced,
        BTreeSet::from([body("2").id])
    );
    assert_eq!(ir.design.scopes[0].current[0].bodies, vec![body("1").id]);
    assert!(design_findings(&ir).is_empty());
}

#[test]
fn a_segment_named_by_a_body_write_use_is_not_unproduced() {
    for (arena, use_record) in [
        (
            "feature_operation_body_image_segment_uses",
            json!({"id":"nx:test:image-use#1", "operation_body_write":"nx:test:write#1", "body_image_data_block":"nx:test:block#1", "segment_body_binding":"nx:segment-body-bindings:binding#1"}),
        ),
        (
            "feature_operation_body_identity_segment_uses",
            json!({"id":"nx:test:identity-use#1", "operation_body_write":"nx:test:write#1", "body_identity":1, "segment_body_binding":"nx:segment-body-bindings:binding#1"}),
        ),
    ] {
        let mut ir = CadIr::empty();
        ir.geometry.bodies = vec![body("1")];
        crate::test_support::with_decode_context(|ctx| {
            let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx"));
            namespace.set_arena(ctx, "segment_body_bindings", &[json!({"id":"nx:segment-body-bindings:binding#1", "stream_link":"nx:segment-stream-links:link#1", "stream_ordinal":0, "stream_kind":"partition", "body_object_index":1, "body_alias_object_index":2, "stream_role":19, "source_offset":0})]).unwrap();
            namespace.set_arena(ctx, arena, &[use_record]).unwrap();
        });
        project_history(&mut ir, &history(vec![native("one", "EXTRUDE")]));
        assert!(ir.design.scopes[0].unproduced.is_empty(), "{arena}");
        assert_eq!(ir.design.scopes[0].current[0].bodies, vec![body("1").id]);
    }
}

pub(super) fn install_expressions(ir: &mut CadIr, rows: &[(&str, &str, &str, Option<&str>)]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let records = rows
        .iter()
        .enumerate()
        .map(|(offset, (key, name, text, owner))| {
            let parsed = crate::om::parameter_name::ParameterName::new((*name).to_owned());
            json!({
                "id": format!("nx:om-entry-0:expression#{key}"),
                "object_id": owner.map(|_| 1),
                "record": owner,
                "name": name,
                "parameter_index": parsed.index(),
                "qualifier": parsed.qualifier(),
                "unit": {"native": "mm"},
                "expression": text,
                "source_entry": "om",
                "source_table": "nx:om-entry-0:expression-table#0",
                "source_offset": offset,
            })
        })
        .collect::<Vec<_>>();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(&ctx, "expressions", &records)
        .unwrap();
}

/// Gives the part named expressions, each with its key, name, text, and unit.
pub(super) fn install_measures(ir: &mut CadIr, rows: &[(&str, &str, &str, &str)]) {
    crate::test_support::with_decode_context(|ctx| {
        let records = rows
            .iter()
            .enumerate()
            .map(|(offset, (key, name, text, unit))| {
                let parsed = crate::om::parameter_name::ParameterName::new((*name).to_owned());
                json!({
                    "id": format!("nx:om-entry-0:expression#{key}"),
                    "name": name,
                    "parameter_index": parsed.index(),
                    "qualifier": parsed.qualifier(),
                    "unit": {"native": unit},
                    "expression": text,
                    "source_entry": "om",
                    "source_table": "nx:om-entry-0:expression-table#0",
                    "source_offset": offset,
                })
            })
            .collect::<Vec<_>>();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(ctx, "expressions", &records)
            .unwrap();
    });
}

pub(super) fn design_findings(ir: &CadIr) -> Vec<String> {
    cadmpeg_check::validate::validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect()
}

fn combine_of(target: BodyOperand) -> Operation {
    operation(
        "combine",
        "SUBTRACT",
        Definition::Combine {
            kind: FeatureBooleanKind::Subtract,
            target,
            tools: BodyOperand::Unread,
        },
    )
}

fn combine(tools: BodyOperand) -> Operation {
    operation(
        "combine",
        "SUBTRACT",
        Definition::Combine {
            kind: FeatureBooleanKind::Subtract,
            target: BodyOperand::Native("nx:target#1".to_owned()),
            tools,
        },
    )
}

#[test]
fn combine_with_current_tool_leaves_disposition_unstated_and_charges_loss() {
    let tool = body("1");
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(tool.clone());
    let tools = BodyOperand::resolved(
        vec![("nx:om-body-object#8".to_owned(), tool.id)],
        "nx:tools#1".to_owned(),
    );
    let losses = project_history(&mut ir, &history(vec![combine(tools)]));
    let FeatureOperation::Combine(combine) = &ir.design.features[0].definition.operation else {
        panic!("combine")
    };
    assert!(combine.tools_after.is_none());
    assert!(losses.iter().any(|loss| loss.code
        == NxLossCode::CombineToolDispositionUnresolved.kind()
        && loss.message.contains("nx:feature-history:feature#combine")));
    assert_eq!(combine.tools.at, Anchor::Input);
    assert_eq!(
        combine.target.as_ref().map(|target| &target.at),
        Some(&Anchor::Input)
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn history_is_one_timeline_in_construction_order() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    project_history(&mut ir, &history(vec![sketch("b"), sketch("a")]));

    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.definition.as_str(), PART_ROOT);
    assert_eq!(scope.roots, [ContainerId::mint(TIMELINE).unwrap()]);
    let [Container::Ordered {
        members,
        rollback: None,
        kind: OrderedKind::Timeline,
        ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one timeline");
    };
    let ids = members
        .iter()
        .map(|member| match member {
            Member::Feature(id) => id.as_str(),
            Member::Container(id) => id.as_str(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "nx:feature-history:feature#b",
            "nx:feature-history:feature#a"
        ]
    );
    let [current] = scope.current.as_slice() else {
        panic!("one current state");
    };
    assert_eq!(
        current.at,
        Position::After(Member::Container(scope.roots[0].clone()))
    );
    assert_eq!(current.bodies, [body("1").id, body("2").id]);
    assert_eq!(ir.design.features.len(), 2);
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.suppressed.is_none()));
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(definition.is_root());
    assert_eq!(definition.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(definition.bodies, [body("1").id, body("2").id]);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_part_with_no_history_states_its_expressions_and_arrangements() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    install_expressions(&mut ir, &[("p1", "p1", "10", None)]);
    let history = History {
        arrangements: vec![
            arrangement(0, "Default", true),
            arrangement(1, "Open", false),
        ],
        ..History::default()
    };
    project_history(&mut ir, &history);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope");
    };
    assert_eq!(scope.definition.as_str(), PART_ROOT);
    assert!(scope.roots.is_empty());
    assert!(scope.current.is_empty());
    assert_eq!(
        scope.unproduced.iter().cloned().collect::<Vec<_>>(),
        [body("1").id, body("2").id]
    );
    assert_eq!(
        scope
            .active_arrangements
            .iter()
            .map(ArrangementId::as_str)
            .collect::<Vec<_>>(),
        ["nx:arrangements:arrangement#0"]
    );
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.features.is_empty());
    let [parameter] = ir.design.parameters.as_slice() else {
        panic!("one parameter");
    };
    assert_eq!(parameter.id.as_str(), "nx:om-entry-0:parameter#p1");
    assert_eq!(parameter.scope.as_str(), PART_ROOT);
    assert_eq!(parameter.owner, None);
    assert_eq!(
        ir.design
            .arrangements
            .iter()
            .map(|arrangement| arrangement.id.as_str())
            .collect::<Vec<_>>(),
        [
            "nx:arrangements:arrangement#0",
            "nx:arrangements:arrangement#1"
        ]
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

fn parameter_use(operation: &str, expression: &str) -> ParameterUse {
    ParameterUse {
        id: format!("nx:feature-history:parameter-use#{operation}-{expression}"),
        expression: format!("nx:om-entry-0:expression#{expression}"),
    }
}

fn parameter_of(key: &str) -> Dimension<cadmpeg_ir::scalar::Length> {
    Dimension::Parameter(ParameterId::mint(format!("nx:om-entry-0:parameter#{key}")).unwrap())
}

#[test]
fn an_operation_binds_each_consumed_expression_and_charges_the_rest() {
    let mut source = operation(
        "blend",
        "BLEND",
        Definition::EdgeBlend(crate::native::operation::EdgeBlend::default()),
    );
    source.uses = ["p1", "p2", "p3"]
        .map(|key| parameter_use("blend", key))
        .into();
    let mut ir = CadIr::empty();
    install_expressions(
        &mut ir,
        &[("p1", "radius", "10", None), ("p2", "width", "10", None)],
    );
    let losses = project_history(&mut ir, &history(vec![source]));
    let feature = &ir.design.features[0];
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("fillet")
    };
    let options = &fillet.native_options;
    assert_eq!(options.len(), 2);
    for key in ["p1", "p2"] {
        assert_eq!(
            options[format!("nx:feature-history:parameter-use#blend-{key}").as_str()],
            NativeOption::Length(parameter_of(key))
        );
    }
    let omitted = losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::FeatureNativeValueOmitted.kind())
        .collect::<Vec<_>>();
    let [omitted] = omitted.as_slice() else {
        panic!("one omission: {omitted:?}");
    };
    assert!(omitted.message.contains(feature.id.as_str()));
    assert!(omitted.message.contains("parameter-use#blend-p3"));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_block_size_is_the_parameter_its_expression_states() {
    use cadmpeg_ir::design::ops::swept::PrimitiveShape;

    let length = |value| cadmpeg_ir::scalar::PositiveLength::new(value).unwrap();
    let mut source = operation(
        "block",
        "BLOCK",
        Definition::Block(crate::native::operation::Block {
            size: Some(crate::native::operation::BlockSize {
                values: [length(10.0), length(20.0), length(30.0)],
                expressions: ["p1", "p2", "p3"]
                    .map(|key| format!("nx:om-entry-0:expression#{key}")),
            }),
            placement: None,
            new_body: false,
            ..Default::default()
        }),
    );
    source.uses = ["p1", "p2"].map(|key| parameter_use("block", key)).into();
    let mut ir = CadIr::empty();
    install_expressions(
        &mut ir,
        &[("p1", "length", "10", None), ("p2", "width", "20", None)],
    );
    project_history(&mut ir, &history(vec![source]));
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature")
    };
    let FeatureOperation::Primitive(block) = &feature.definition.operation else {
        panic!("primitive")
    };
    let parameter = |key: &str| {
        Dimension::Parameter(ParameterId::mint(format!("nx:om-entry-0:parameter#{key}")).unwrap())
    };
    assert_eq!(
        block.shape,
        PrimitiveShape::Box {
            size: [
                Some(parameter("p1")),
                Some(parameter("p2")),
                Some(Dimension::Literal(length(30.0))),
            ],
        }
    );
    assert!(block.native_options.is_empty());
    assert_eq!(feature.unstated, Some(Unstated::Members));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn an_unnamed_record_charges_a_loss_naming_it() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    install_expressions(&mut ir, &[("p1", "p1", "10", None), ("p2", "", "10", None)]);
    let history = History {
        arrangements: vec![
            arrangement(0, "Default", true),
            arrangement(1, "", false),
            arrangement(2, " ", false),
        ],
        ..History::default()
    };
    let losses = project_history(&mut ir, &history);
    assert_eq!(
        ir.design
            .arrangements
            .iter()
            .map(|arrangement| arrangement.name.as_ref().map(NonBlankString::as_str))
            .collect::<Vec<_>>(),
        [Some("Default"), None, None]
    );
    assert_eq!(ir.design.parameters.len(), 1);
    let charged = losses
        .iter()
        .map(|loss| (loss.code.clone(), loss.message.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        charged,
        [
            (
                NxLossCode::ParameterUnnamed.kind(),
                "NX expression nx:om-entry-0:parameter#p2 stores a blank name and has no design record."
            ),
            (
                NxLossCode::ConfigurationStateUnresolved.kind(),
                "The decoder reads no component suppression and no positioning of the 3 NX arrangement(s)."
            ),
        ]
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_part_whose_only_expression_is_unnamed_states_no_scope() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    install_expressions(&mut ir, &[("p1", "", "10", None)]);
    let losses = project_history(&mut ir, &History::default());
    assert!(ir.design.scopes.is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn arrangements_are_positional_and_the_active_one_is_in_force() {
    let mut ir = CadIr::empty();
    let history = History {
        operations: vec![sketch("a")],
        arrangements: vec![
            arrangement(0, "Default", false),
            arrangement(1, "Open", true),
        ],
        ..History::default()
    };
    project_history(&mut ir, &history);
    let names = ir
        .design
        .arrangements
        .iter()
        .map(|arrangement| {
            (
                arrangement.id.as_str(),
                arrangement.name.as_ref().map(NonBlankString::as_str),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            ("nx:arrangements:arrangement#0", Some("Default")),
            ("nx:arrangements:arrangement#1", Some("Open"))
        ]
    );
    assert!(ir
        .design
        .arrangements
        .iter()
        .all(|arrangement| arrangement.kind.is_none()
            && arrangement.overrides == Overrides::default()));
    assert_eq!(
        ir.design
            .arrangements
            .iter()
            .map(|arrangement| arrangement.unstated)
            .collect::<Vec<_>>(),
        [Some(Unstated::Members), None]
    );
    assert_eq!(
        ir.design.scopes[0]
            .active_arrangements
            .iter()
            .map(ArrangementId::as_str)
            .collect::<Vec<_>>(),
        ["nx:arrangements:arrangement#1"]
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

fn operation_of(source: Operation) -> (FeatureOperation, bool) {
    let ir = stated(source);
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    (
        feature.definition.operation.clone(),
        feature.unstated.is_some(),
    )
}

#[test]
fn a_body_operand_is_of_the_state_that_enters_its_operation() {
    let target = body("1");
    let operand = BodyOperand::resolved(
        vec![("nx:om-body-object#94".to_owned(), target.id.clone())],
        "nx:om-object-index#94".to_owned(),
    );
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(target.clone());
    let blend = operation(
        "blend",
        "BLEND",
        Definition::EdgeBlend(crate::native::operation::EdgeBlend::default()),
    );
    project_history(&mut ir, &history(vec![combine_of(operand), blend]));
    let combine = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Combine(combine) => Some(combine),
            _ => None,
        })
        .expect("combine");
    let target_selection = combine.target.as_ref().expect("target");
    assert_eq!(target_selection.at, Anchor::Input);
    let Picks::Named(picks) = &target_selection.picks else {
        panic!("a named pick");
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick");
    };
    assert_eq!(pick.resolved, None);
    let entry = &ir.design.names.entries()[&EntityRef::Body(target.id)];
    assert_eq!(entry.name, None);
    assert_eq!(entry.native, pick.native);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_hole_axis_is_a_coincidence_and_no_direction() {
    use cadmpeg_ir::design::ops::dressup::HolePositions;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};

    use crate::native::operation::{Hole, HoleHead, HolePosition};

    let origin = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
    let axis = NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let hole = |position| {
        let hole = Hole {
            head: HoleHead::Plain,
            near_chamfer: None,
            far_chamfer: None,
            diameter: None,
            extent: None,
            positions: vec![position],
            resolved: None,
        };
        let (FeatureOperation::Hole(hole), true) =
            operation_of(operation("hole", "SIMPLE HOLE", Definition::Hole(hole)))
        else {
            panic!("a marked hole");
        };
        hole
    };
    let on_axis = hole(HolePosition::Axis { origin, axis });
    let HolePositions::Placed(points) = &on_axis.positions else {
        panic!("a placed position");
    };
    assert_eq!(points[0].resolved, None);
    assert!(on_axis.direction.is_none());
    let directed = hole(HolePosition::Directed {
        position: origin,
        direction: axis,
    });
    let HolePositions::Placed(points) = &directed.positions else {
        panic!("a placed position");
    };
    assert_eq!(points[0].resolved, Some(origin));
    assert!(directed.direction.is_some());
}

#[test]
fn a_write_carries_the_owner_and_value_of_an_nx_expression() {
    use cadmpeg_ir::design::expr::{Expression, Neutral};
    use cadmpeg_ir::design::expr_eval::{evaluate, Value};
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    use cadmpeg_test_support::EditableDecodeResult;

    let mut payload =
        crate::test_support::test_om::segment_om_record_area_with_input_store_payload();
    payload.extend_from_slice(b"hostglobalvariables");
    for formula in ["p101: 10", "p102: 15", "p103: p101 + p102"] {
        let text = format!("(Number [mm]) {formula}; ");
        payload.extend_from_slice(&[0x99, 0x04, u8::try_from(text.len() + 2).expect("length")]);
        payload.extend_from_slice(text.as_bytes());
        payload.push(0);
    }
    let fixture = crate::test_support::test_prt::prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        payload,
    )]);
    let decoded = decode_prt(fixture);
    let decoded = EditableDecodeResult::from(decoded);
    let ir = decoded.ir();
    let sum = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "p103")
        })
        .expect("design parameter");
    let expressions = &ir.native.namespace_any("nx").unwrap().arenas()["expressions"];
    let source = expressions
        .iter()
        .map(|record| json::to_value(record).unwrap())
        .find(|record| record["name"] == "p103")
        .unwrap();
    assert_eq!(source["value"], 25.0);
    assert_eq!(
        sum.native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        source["id"].as_str()
    );
    assert_eq!(sum.owner, None);
    assert_eq!(sum.value, None);
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))) = &sum.definition
    else {
        panic!("a neutral tree: {:?}", sum.definition)
    };
    let evaluated = evaluate(tree, &mut |reference| {
        let cadmpeg_ir::design::dimension::RefTarget::Parameter(target) = &reference.target else {
            return None;
        };
        let addend = ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == target)?;
        match addend.value {
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => {
                Some(Value::Number {
                    value,
                    quantity: cadmpeg_ir::design::units::Quantity::LENGTH,
                })
            }
            _ => None,
        }
    })
    .expect("the tree evaluates");
    assert_eq!(
        evaluated,
        Value::Number {
            value: cadmpeg_ir::scalar::FiniteReal::new(25.0).unwrap(),
            quantity: cadmpeg_ir::design::units::Quantity::LENGTH,
        }
    );
    let encoded = ir.to_canonical_json().expect("serialize CADIR");
    let read = CadIr::from_json(&encoded).expect("read CADIR");
    assert_eq!(read.design.parameters, ir.design.parameters);
}

#[test]
fn resolved_datums_state_their_cached_geometry_while_keeping_unread_inputs() {
    use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    let origin = FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
    let frame = FrameValue {
        origin,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let plane = PlaneValue {
        origin,
        normal: UnitVector3::Z_AXIS,
        x_axis: UnitVector3::X_AXIS,
    };
    let axis = AxisValue {
        origin,
        direction: UnitVector3::Y_AXIS,
    };

    let ops = vec![
        operation(
            "csys",
            "DATUM_CSYS",
            Definition::Datum(crate::native::operation::DatumKind::CoordinateSystem(Some(
                frame.clone(),
            ))),
        ),
        operation(
            "plane",
            "DATUM_PLANE",
            Definition::Datum(crate::native::operation::DatumKind::Plane(Some(
                plane.clone(),
            ))),
        ),
        operation(
            "axis",
            "DATUM_AXIS",
            Definition::Datum(crate::native::operation::DatumKind::Axis(Some(
                axis.clone(),
            ))),
        ),
        operation(
            "point",
            "POINT",
            Definition::Datum(crate::native::operation::DatumKind::Point(Some(origin))),
        ),
    ];
    let mut ir = CadIr::empty();
    let _losses = project_history(&mut ir, &history(ops));
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.check == cadmpeg_ir::report::check::Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert_eq!(findings, Vec::<String>::new());

    let mut checked = 0usize;
    for feature in &ir.design.features {
        if let FeatureOperation::Datum(datum) = &feature.definition.operation {
            match &datum.element {
                DatumElement::Frame(c) => assert_eq!(c.resolved.as_ref(), Some(&frame)),
                DatumElement::Plane(c) => assert_eq!(c.resolved.as_ref(), Some(&plane)),
                DatumElement::Axis(c) => assert_eq!(c.resolved.as_ref(), Some(&axis)),
                DatumElement::Points(pts) => assert_eq!(pts[0].resolved, Some(origin)),
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 4);
}

#[test]
fn resolved_holes_patterns_primitives_and_thicken_project_and_validate() {
    use cadmpeg_ir::design::construction::{AxisValue, FrameValue};
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::dressup::{HoleBottom, HoleHead, HoleShape};
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    use crate::native::operation::{
        Block, FaceOperand, Hole, HoleHead as HeadRecord, PrimitiveMode, Sphere,
    };
    use crate::om::feature_constructions::holes_patterns::ResolvedLinearRun;
    use crate::om::feature_constructions::{
        ResolvedHole, ResolvedHoleShape, ResolvedPattern, ResolvedThicken,
    };

    let mut ir = CadIr::empty();
    let rows = [
        ("1", "p_dia", "10", "mm"),
        ("2", "p_dep", "20", "mm"),
        ("3", "p_hdia", "16", "mm"),
        ("4", "p_hdep", "5", "mm"),
        ("5", "p_tip_flat", "0", "deg"),
        ("6", "p_tip_drill", "118", "deg"),
        ("7", "p_pitch", "25", "mm"),
        ("8", "p_ang", "90", "deg"),
        ("9", "p_neg_t", "-2.5", "mm"),
        ("10", "p_zero", "0", "mm"),
    ];
    crate::test_support::with_decode_context(|ctx| {
        let records = rows
            .iter()
            .enumerate()
            .map(|(offset, (key, name, text, unit))| {
                let parsed = crate::om::parameter_name::ParameterName::new((*name).to_owned());
                json!({
                    "id": format!("nx:om-entry-0:expression#{key}"),
                    "name": name,
                    "parameter_index": parsed.index(),
                    "qualifier": parsed.qualifier(),
                    "unit": {"native": unit},
                    "expression": text,
                    "source_entry": "om",
                    "source_table": "nx:om-entry-0:expression-table#0",
                    "source_offset": offset,
                })
            })
            .collect::<Vec<_>>();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
            .set_arena(ctx, "expressions", &records)
            .unwrap();
    });

    let origin = FinitePoint3::new(Point3::new(10.0, 20.0, 30.0)).unwrap();
    let neg_z = UnitVector3::normalized(Vector3::new(0.0, 0.0, -1.0)).unwrap();
    let frame = FrameValue {
        origin,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };

    let ops = vec![
        operation(
            "h_cbore",
            "CBORE_HOLE",
            Definition::Hole(Hole {
                positions: Vec::new(),
                diameter: None,
                head: HeadRecord::Unread,
                extent: None,
                near_chamfer: None,
                far_chamfer: None,
                resolved: Some(ResolvedHole {
                    shape: ResolvedHoleShape::HeadedBlind {
                        diameter_expression: "p_dia".to_owned(),
                        head_diameter_expression: "p_hdia".to_owned(),
                        depth_expression: "p_dep".to_owned(),
                        head_second_expression: "p_hdep".to_owned(),
                        tip_angle_expression: Some("p_tip_flat".to_owned()),
                    },
                    direct_placement: Some((origin, neg_z)),
                    package_points: Vec::new(),
                }),
            }),
        ),
        operation(
            "h_drill",
            "SIMPLE HOLE",
            Definition::Hole(Hole {
                positions: Vec::new(),
                diameter: None,
                head: HeadRecord::Unread,
                extent: None,
                near_chamfer: None,
                far_chamfer: None,
                resolved: Some(ResolvedHole {
                    shape: ResolvedHoleShape::SimpleBlind {
                        diameter_expression: "p_dia".to_owned(),
                        depth_expression: "p_dep".to_owned(),
                        tip_angle_expression: Some("p_tip_drill".to_owned()),
                    },
                    direct_placement: None,
                    package_points: vec![origin],
                }),
            }),
        ),
        operation(
            "h_until_sel",
            "HOLE PACKAGE",
            Definition::Hole(Hole {
                positions: Vec::new(),
                diameter: None,
                head: HeadRecord::Unread,
                extent: None,
                near_chamfer: None,
                far_chamfer: None,
                resolved: Some(ResolvedHole {
                    shape: ResolvedHoleShape::HeadedOpen {
                        diameter_expression: "p_dia".to_owned(),
                        head_diameter_expression: "p_hdia".to_owned(),
                        head_second_expression: "p_hdep".to_owned(),
                        tip_angle_expression: Some("p_tip_flat".to_owned()),
                        through: false,
                    },
                    direct_placement: None,
                    package_points: vec![origin],
                }),
            }),
        ),
        operation(
            "h_simple_until_sel",
            "SIMPLE HOLE",
            Definition::Hole(Hole {
                positions: Vec::new(),
                diameter: None,
                head: HeadRecord::Unread,
                extent: None,
                near_chamfer: None,
                far_chamfer: None,
                resolved: Some(ResolvedHole {
                    shape: ResolvedHoleShape::SimpleOpen {
                        diameter_expression: "p_dia".to_owned(),
                        tip_angle_expression: Some("p_tip_flat".to_owned()),
                        through: false,
                    },
                    direct_placement: None,
                    package_points: Vec::new(),
                }),
            }),
        ),
        operation(
            "pat_lin",
            "Pattern Feature",
            Definition::Pattern {
                geometry: false,
                repeats: None,
                resolved: Some(ResolvedPattern::Linear {
                    first: ResolvedLinearRun {
                        count: 4,
                        pitch_expression: "p_pitch".to_owned(),
                        direction: Some(UnitVector3::X_AXIS),
                    },
                    second: None,
                }),
            },
        ),
        operation(
            "pat_circ",
            "Pattern Geometry",
            Definition::Pattern {
                geometry: true,
                repeats: None,
                resolved: Some(ResolvedPattern::Circular {
                    axis: AxisValue {
                        origin,
                        direction: UnitVector3::Z_AXIS,
                    },
                    count: 4,
                    pitch_angle_expression: "p_ang".to_owned(),
                    radial: Some((2, "p_pitch".to_owned())),
                }),
            },
        ),
        operation(
            "sph",
            "SPHERE",
            Definition::ResolvedSphere {
                center: origin,
                diameter_expression: "p_dia".to_owned(),
                mode: Some(PrimitiveMode::Create),
            },
        ),
        operation(
            "blk",
            "BLOCK",
            Definition::Block(Block {
                size: None,
                placement: None,
                new_body: true,
                resolved_frame: Some(frame),
                resolved_expressions: Some([
                    "p_dia".to_owned(),
                    "p_dep".to_owned(),
                    "p_pitch".to_owned(),
                ]),
            }),
        ),
        operation(
            "thk",
            "THICKEN_SHEET",
            Definition::Thicken {
                faces: FaceOperand::Unread,
                thickness: None,
                side: None,
                resolved: Some(ResolvedThicken {
                    first_offset_expression: "p_neg_t".to_owned(),
                    second_offset_expression: "p_zero".to_owned(),
                }),
            },
        ),
        operation(
            "sph_bare",
            "SPHERE",
            Definition::Sphere(Sphere {
                center: origin,
                radius: PositiveLength::new(5.0).unwrap(),
            }),
        ),
    ];

    let _losses = project_history(&mut ir, &history(ops));
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert_eq!(findings, Vec::<String>::new());

    let by_key = |key: &str| {
        let target = format!("nx:feature-history:feature#{key}");
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str() == target)
            .expect("feature")
            .definition
            .operation
    };

    // Verify specific projected shapes.
    let FeatureOperation::Hole(h0) = by_key("h_cbore") else {
        panic!("expected cbore hole");
    };
    let HoleShape::Bore(b0) = &h0.shape else {
        panic!("expected bore");
    };
    assert!(matches!(b0.head, Some(HoleHead::Counterbore { .. })));
    assert_eq!(b0.bottom, Some(HoleBottom::Flat));

    let FeatureOperation::Hole(h1) = by_key("h_drill") else {
        panic!("expected drill hole");
    };
    let HoleShape::Bore(b1) = &h1.shape else {
        panic!("expected bore");
    };
    assert!(matches!(b1.bottom, Some(HoleBottom::DrillPoint { .. })));

    for key in ["h_until_sel", "h_simple_until_sel"] {
        let FeatureOperation::Hole(h) = by_key(key) else {
            panic!("expected until-selected hole {key}");
        };
        assert!(matches!(
            h.extent,
            Some(Limit::ToGeometry {
                offset: None,
                extend: None,
                far: None,
                ..
            })
        ));
    }

    let FeatureOperation::Pattern(p_lin) = by_key("pat_lin") else {
        panic!("expected linear pattern");
    };
    assert!(matches!(p_lin.seeds, PatternSeeds::Features { .. }));
    assert!(matches!(p_lin.layout, PatternLayout::Linear(_)));

    let FeatureOperation::Pattern(p_circ) = by_key("pat_circ") else {
        panic!("expected circular pattern");
    };
    assert!(matches!(p_circ.seeds, PatternSeeds::Bodies { .. }));
    assert!(matches!(p_circ.layout, PatternLayout::Circular(_)));

    let FeatureOperation::Thicken(thk) = by_key("thk") else {
        panic!("expected thicken");
    };
    assert!(matches!(
        thk.thickness,
        Some(Thickness::OneSide {
            side: Some(WallSide::Inside),
            ..
        })
    ));
}
