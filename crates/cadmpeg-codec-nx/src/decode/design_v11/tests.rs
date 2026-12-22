// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::body::{PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::{Body, BodyKind};

use super::*;
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::{
    ArrangementRecord, BodyOperand, DatumKind, Extrude, ExtrudeForm, Operation, ParameterUse,
    SketchEntityKind, SketchEntityRecord, SketchRecord, WaveSource,
};

/// The operation `key` of a feature history.
pub(super) fn operation(key: &str, label: &str, definition: Definition) -> Operation {
    Operation {
        id: FeatureId::mint(format!("nx:feature-history:feature#{key}")).expect("id"),
        label: label.to_owned(),
        native_ref: format!("nx:feature-history:operation-label#{key}"),
        definition,
        outputs: Vec::new(),
        parents: Vec::new(),
        uses: Vec::new(),
    }
}

pub(super) fn sketch(key: &str) -> Operation {
    let record = SketchRecord {
        id: SketchId::mint(format!("nx:feature-history:sketch#{key}")).expect("id"),
        native_ref: format!("nx:feature-history:operation-label#{key}"),
        entities: Vec::new(),
    };
    operation(key, "SKETCH", Definition::Sketch(record))
}

/// A native entity of a sketch.
pub(super) fn entity(key: &str) -> SketchEntityRecord {
    SketchEntityRecord {
        id: SketchEntityId::mint(format!("nx:feature-history:sketch-entity#{key}")).expect("id"),
        kind: SketchEntityKind::CoordinatePair,
        native_ref: format!("nx:feature-history:point#{key}"),
        source_offset: 0,
    }
}

fn native(key: &str, label: &str) -> Operation {
    let parameters = BTreeMap::new();
    operation(key, label, Definition::Native { parameters })
}

pub(super) fn history(operations: Vec<Operation>) -> History {
    History {
        operations,
        ..History::default()
    }
}

/// States `history` in `ir`, and returns the losses it charges.
pub(super) fn project_history(ir: &mut CadIr, history: &History) -> Vec<LossNote> {
    let (definition, _) = root_definition(ir).expect("root definition");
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
            .chain(entities.map(|entity| entity.native_ref.as_str()))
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

/// The design of one operation.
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
    Body {
        id: BodyId::mint(format!("nx:s0:body#{key}")).expect("id"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }
}

#[test]
fn segment_backed_input_without_operations_uses_expression_scope() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    crate::test_support::with_decode_context(|ctx| {
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx")).set_arena(ctx, "segment_body_bindings", &[json!({
            "id": "nx:segment-body-bindings:binding#1", "stream_link": "nx:segment-stream-links:link#1", "stream_ordinal": 0,
            "stream_kind": "partition", "body_object_index": 1, "body_alias_object_index": 2,
            "stream_role": 19, "source_offset": 0
        })]).unwrap();
    });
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
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    crate::test_support::with_decode_context(|ctx| {
        ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("nx")).set_arena(ctx, "segment_body_bindings", &[json!({
            "id": "nx:segment-body-bindings:binding#1", "stream_link": "nx:segment-stream-links:link#1", "stream_ordinal": 0,
            "stream_kind": "partition", "body_object_index": 1, "body_alias_object_index": 2,
            "stream_role": 19, "source_offset": 0
        })]).unwrap();
    });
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

fn design_findings(ir: &CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn extrude_preserves_native_profile_and_output() {
    use cadmpeg_ir::design::options::{BodyForm, Boolean};
    use cadmpeg_ir::design::selection::Picks;

    let ir = stated(operation(
        "extrude",
        "EXTRUDE",
        Definition::Extrude(Extrude {
            profile: Some("nx:profile#1".to_owned()),
            new_body: true,
            form: Some(ExtrudeForm::Solid),
        }),
    ));
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature")
    };
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude")
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert_eq!(
        extrude.profile.native.as_ref().unwrap().as_slice(),
        ["nx:profile#1"]
    );
    assert_eq!(extrude.output.body, Some(BodyForm::Solid));
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    assert!(extrude.direction.is_none());
    assert!(extrude.span.is_none());
    assert_eq!(feature.unstated, Some(Unstated::Members));
}

/// A Boolean whose target is `target`.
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
fn combine_preserves_operation_and_input_local_selections() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::Picks;

    let ir = stated(combine(BodyOperand::local(
        vec!["nx:body#2".to_owned(), "nx:body#3".to_owned()],
        "nx:tools#1".to_owned(),
    )));
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature")
    };
    let FeatureOperation::Combine(combine) = &feature.definition.operation else {
        panic!("combine")
    };
    assert_eq!(combine.op, Some(BooleanOp::Cut));
    let target = combine.target.as_ref().unwrap();
    assert_eq!(target.native.as_ref().unwrap().as_slice(), ["nx:target#1"]);
    assert!(matches!(&combine.tools.picks, Picks::Named(members) if members.as_slice().len() == 2));
    assert_eq!(
        combine.tools.native.as_ref().unwrap().as_slice(),
        ["nx:tools#1"]
    );
    assert_eq!(combine.tools_after, Some(ToolDisposition::Consumed));
    assert_eq!(feature.unstated, None);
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
fn the_root_definition_of_a_part_is_stated_here() {
    let mut ir = CadIr::empty();
    let (first, minted) = root_definition(&mut ir).unwrap();
    assert!(minted);
    assert_eq!(root_definition(&mut ir).unwrap(), (first, false));
}

#[test]
fn a_part_with_no_history_and_no_scope_record_states_no_design_records() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    project_history(&mut ir, &History::default());
    assert_eq!(
        json::to_value(&ir.design).unwrap(),
        json::to_value(&CadIr::empty().design).unwrap()
    );
    assert_eq!(
        ir.model.product_definitions[0].bodies,
        [body("1").id, body("2").id]
    );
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

#[test]
fn a_parameter_owned_by_a_history_feature_states_its_owner() {
    use cadmpeg_ir::design::parameter::ParameterOwner;

    let mut ir = CadIr::empty();
    let owner = sketch("owner");
    let expected = owner.id.clone();
    install_expressions(&mut ir, &[("p1", "p1", "10", Some(expected.as_str()))]);
    project_history(&mut ir, &history(vec![owner]));
    assert_eq!(
        ir.design.parameters[0].owner,
        Some(ParameterOwner::Feature(expected))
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

/// A use whose operand role is unread is an option of the operation under the
/// use's own id. A use of no stated parameter charges a loss that names the
/// feature.
#[test]
fn an_operation_binds_each_consumed_expression_and_charges_the_rest() {
    let mut source = operation("blend", "BLEND", Definition::EdgeBlend);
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

/// Stored geometry keeps the expressions its operation consumes.
#[test]
fn stored_geometry_binds_each_consumed_expression() {
    let mut source = operation("brep", "BREP", Definition::StoredBrep);
    source.uses = vec![parameter_use("brep", "p1")];
    let mut ir = CadIr::empty();
    install_expressions(&mut ir, &[("p1", "width", "10", None)]);
    let losses = project_history(&mut ir, &history(vec![source]));
    let FeatureOperation::Stored { native_options, .. } =
        &ir.design.features[0].definition.operation
    else {
        panic!("stored geometry")
    };
    assert_eq!(
        native_options["nx:feature-history:parameter-use#brep-p1"],
        NativeOption::Length(parameter_of("p1"))
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code == NxLossCode::FeatureNativeValueOmitted.kind()));
}

/// A block size that a length expression gives is that expression's
/// parameter, and the use is no option of the operation.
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
fn an_assembly_root_is_the_scope_definition() {
    const ASSEMBLY_ROOT: &str = "nx:assembly:product-definition#root";
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(
        ProductDefinitionId::mint(ASSEMBLY_ROOT).unwrap(),
        ExternalDocument::default(),
    );
    root.kind = Some(ProductDefinitionKind::Assembly);
    ir.model.product_definitions.push(root);
    project_history(&mut ir, &history(vec![sketch("a")]));
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.design.scopes[0].definition.as_str(), ASSEMBLY_ROOT);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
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

/// An occurrence under the arrangement in force holds its base placement.
#[test]
fn an_occurrence_under_the_arrangement_in_force_has_its_stored_placement() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::ids::OccurrenceId;
    use cadmpeg_ir::products::{Occurrence, Storage};
    use cadmpeg_ir::transform::Transform;

    let mut ir = CadIr::empty();
    root_definition(&mut ir).expect("root definition");
    let child = ProductDefinitionId::mint("nx:test:product-definition#child").expect("id");
    let placed = OccurrenceId::mint("nx:test:occurrence#0").expect("id");
    let placement = Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ])
    .expect("placement");
    ir.model.product_definitions[0]
        .occurrences
        .push(placed.clone());
    ir.model
        .product_definitions
        .push(ProductDefinition::new(child.clone(), Storage::Embedded));
    ir.model
        .occurrences
        .push(Occurrence::new(placed.clone(), child, Some(placement)));
    let history = History {
        arrangements: vec![
            arrangement(0, "Default", true),
            arrangement(1, "Open", false),
        ],
        ..History::default()
    };
    project_history(&mut ir, &history);
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(placed),
        configuration: None,
    }]);
    assert_eq!(
        ir.effective_transform(&path).expect("stated placement"),
        Some(placement)
    );
}

/// The operation that states `source`, and whether the feature is marked.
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
fn an_unknown_label_keeps_its_nx_kind() {
    assert_eq!(
        operation_of(native("native", "TUBE")),
        (
            FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("nx:TUBE"),
                marker: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            },
            false
        )
    );
}

/// A typed operation states its unread constructions as unread, with no mark.
#[test]
fn an_operation_of_unread_selections_is_typed() {
    use cadmpeg_ir::design::ops::datum::DatumElement;

    let datum = operation(
        "datum",
        "DATUM_CSYS",
        Definition::Datum(DatumKind::CoordinateSystem),
    );
    let (FeatureOperation::Datum(datum), false) = operation_of(datum) else {
        panic!("an unmarked datum");
    };
    assert!(matches!(datum.element, DatumElement::Frame(frame) if frame.resolved.is_none()));
    let extract = operation("extract", "EXTRACT_FACE", Definition::ExtractFace);
    let (FeatureOperation::Extract(extract), false) = operation_of(extract) else {
        panic!("an unmarked extract");
    };
    assert_eq!(extract.reversed, None);
}

/// A dimension with no unread form is absent, and the feature says so.
#[test]
fn an_operation_of_unread_dimensions_is_typed_and_marked() {
    for (definition, family) in [
        (Definition::EdgeBlend, "fillet"),
        (Definition::FaceBlend, "fillet"),
        (Definition::Chamfer, "chamfer"),
        (Definition::Shell, "shell"),
        (Definition::Draft, "draft"),
        (Definition::Rib, "rib"),
        (Definition::FillHole, "patch"),
        (Definition::ExtendSheet, "extend"),
        (Definition::TrimSheet, "split"),
        (Definition::Cylinder { mode: None }, "primitive"),
        (Definition::BridgeCurve, "curve"),
        (Definition::ProjectedCurve, "curve"),
    ] {
        let (operation, marked) = operation_of(operation("a", "LABEL", definition));
        let wire = json::to_value(&operation).unwrap();
        assert_eq!(wire["kind"], json!(family));
        assert!(marked, "{family}");
    }
}

/// Text states its characters and font and no placement, and the part charges
/// its unread operands.
#[test]
fn a_text_operation_is_a_text_curve_of_unread_placement() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;

    let text = || {
        operation(
            "text",
            "TEXT",
            Definition::TextCurve {
                content: cadmpeg_core::nonblank_literal!("plate label"),
                font: Some(cadmpeg_core::nonblank_literal!("Arial")),
            },
        )
    };
    let (FeatureOperation::Curve(curve), true) = operation_of(text()) else {
        panic!("a marked curve");
    };
    let CurveDefinition::Text(curve) = curve.definition else {
        panic!("a text curve");
    };
    assert_eq!(curve.text.content.as_str(), "plate label");
    assert_eq!(
        curve.text.font,
        Some(cadmpeg_core::nonblank_literal!("Arial"))
    );
    assert!(curve.text.height.is_none());
    assert_eq!(curve.placement, None);

    let mut ir = CadIr::empty();
    let losses = project_history(&mut ir, &history(vec![text()]));
    assert!(ir.model.pmi.is_empty());
    let [incomplete] = losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::FeatureConstructionIncomplete.kind())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one operation of unread operands: {losses:?}");
    };
    assert!(incomplete.message.contains("TEXT"), "{incomplete:?}");
}

#[test]
fn an_associative_line_is_a_constructed_curve_of_unread_references() {
    let (stated, marked) = operation_of(operation("line", "LINE", Definition::AssociativeLine));
    assert!(!marked);
    let FeatureOperation::Curve(curve) = stated else {
        panic!("a curve feature");
    };
    let cadmpeg_ir::design::ops::surface::CurveDefinition::Constructed(construction) =
        curve.definition
    else {
        panic!("a constructed curve");
    };
    assert_eq!(construction.resolved, None);
    let [input] = construction.inputs.as_slice() else {
        panic!("one construction input");
    };
    assert_eq!(input.role, None);
    assert!(matches!(
        &input.reference,
        Some(cadmpeg_ir::design::construction::InputReference::Picks(selection))
            if selection.picks == Picks::Unread
    ));

    let mut ir = CadIr::empty();
    let losses = project_history(
        &mut ir,
        &history(vec![operation("line", "LINE", Definition::AssociativeLine)]),
    );
    let [incomplete] = losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::FeatureConstructionIncomplete.kind())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one operation of unread operands: {losses:?}");
    };
    assert!(incomplete.message.contains("LINE"), "{incomplete:?}");
}

#[test]
fn a_construction_with_no_unread_form_is_unresolved_with_its_family() {
    for (definition, family) in [
        (Definition::Loft, OperationFamily::Loft),
        (Definition::MoveFace, OperationFamily::MoveFaces),
        (Definition::MoveObject, OperationFamily::TransformBodies),
        (Definition::Pattern, OperationFamily::Pattern),
        (Definition::Revolve, OperationFamily::Revolve),
        (Definition::Sweep, OperationFamily::Sweep),
        (Definition::RuledSurface, OperationFamily::ImplicitSweep),
        (Definition::BoundedPlane, OperationFamily::Patch),
        (Definition::Subdivision, OperationFamily::Form),
    ] {
        assert_eq!(
            operation_of(operation("a", "LABEL", definition)),
            (FeatureOperation::unresolved(family), false)
        );
    }
}

#[test]
fn a_mirror_feature_is_a_mirror_of_unread_seed_features_about_an_unread_plane() {
    let (stated, marked) = operation_of(operation(
        "mirror",
        "Mirror Feature",
        Definition::MirrorFeature,
    ));
    assert!(!marked);
    let FeatureOperation::Pattern(pattern) = stated else {
        panic!("a pattern");
    };
    let PatternSeeds::Features { features, method } = &pattern.seeds else {
        panic!("feature seeds");
    };
    assert_eq!(features.picks, Picks::Unread);
    assert_eq!(*method, None);
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("a mirror layout");
    };
    assert_eq!(mirror.plane, super::operation::resolved_construction(None));
    assert_eq!(mirror.stitch_tolerance, None);
    assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
}

#[test]
fn stored_geometry_whose_bodies_are_unread_is_marked() {
    let stored = |bodies| FeatureOperation::Stored {
        bodies,
        tessellations: Vec::new(),
        origin: StoredOrigin::Base {},
        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
    };
    let mut brep = operation("brep", "BREP", Definition::StoredBrep);
    brep.outputs = vec![body("1").id];
    assert_eq!(
        operation_of(brep),
        (stored(Some(vec![body("1").id])), false)
    );
    let snapshot = operation("snapshot", "MASTER SNAPSHOT BODY", Definition::Snapshot);
    assert_eq!(operation_of(snapshot), (stored(None), true));
}

/// A WAVE link keeps the handle of the source face that its cache names.
#[test]
fn a_wave_face_link_is_a_linked_stored_copy() {
    let source = WaveSource {
        face: "RM1.prt R0000000100000000".to_owned(),
    };
    let mut record = operation("link", "LINKED_FACE", Definition::LinkedFace(Some(source)));
    record.outputs = vec![body("1").id];
    let (operation, marked) = operation_of(record);
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        tessellations,
        origin: StoredOrigin::Linked(link),
        ..
    } = operation
    else {
        panic!("a linked stored copy");
    };
    assert_eq!(bodies, [body("1").id]);
    assert!(tessellations.is_empty());
    assert_eq!(
        link.source.unwrap().native.unwrap().as_slice(),
        ["RM1.prt R0000000100000000"]
    );
    assert!(!marked);
}

#[test]
fn a_wave_face_link_with_unresolved_bodies_is_marked() {
    let record = operation("link", "LINKED_FACE", Definition::LinkedFace(None));
    let (
        FeatureOperation::Stored {
            bodies: None,
            origin: StoredOrigin::Linked(link),
            ..
        },
        true,
    ) = operation_of(record)
    else {
        panic!("a marked linked copy");
    };
    assert_eq!(json::to_value(link).unwrap(), json!({}));
}

/// A symbolic thread states the size its designation gives, and cuts no
/// geometry.
#[test]
fn a_symbolic_thread_states_its_nominal_size() {
    use cadmpeg_ir::design::ops::dressup::StandardSize;

    let length = |value| cadmpeg_ir::scalar::PositiveLength::new(value).unwrap();
    let standard = StandardSize {
        standard: cadmpeg_core::nonblank_literal!("Metric"),
        kind: None,
        size: Some(Dimension::Literal(cadmpeg_core::nonblank_literal!(
            "M12_x_1.75"
        ))),
        class: None,
    };
    let record = crate::native::operation::SymbolicThread {
        diameter: Some(length(12.0)),
        pitch: Some(length(1.75)),
        standard: Some(standard.clone()),
        mode: NonBlankString::new("Cut"),
        ..Default::default()
    };
    let (stated, marked) = operation_of(operation(
        "thread",
        "SYMBOLIC_THREAD",
        Definition::SymbolicThread(record),
    ));
    let FeatureOperation::Thread(thread) = stated else {
        panic!("a thread");
    };
    assert_eq!(thread.spec.standard, Some(standard));
    assert_eq!(
        thread.spec.major_diameter,
        Some(Dimension::Literal(length(12.0)))
    );
    assert_eq!(thread.spec.pitch, Some(Dimension::Literal(length(1.75))));
    assert_eq!(thread.spec.modeled, Some(Dimension::Literal(false)));
    assert_eq!(
        thread.native_options,
        BTreeMap::from([(
            cadmpeg_ir::codec_name!("nx:mode"),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("Cut")))
        )])
    );
    assert_eq!(thread.start, None);
    assert_eq!(thread.spec.hand, None);
    assert_eq!(thread.spec.length, None);
    assert!(marked, "an unread start, hand, and length");
}

/// A Boolean that a later operation follows picks its bodies in the state
/// that enters it, also where the decoder finds them in the current geometry.
/// The current body holds the name that the pick holds.
#[test]
fn a_body_operand_is_of_the_state_that_enters_its_operation() {
    let target = body("1");
    let operand = BodyOperand::resolved(
        vec![("nx:om-body-object#94".to_owned(), target.id.clone())],
        "nx:om-object-index#94".to_owned(),
    );
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(target.clone());
    let blend = operation("blend", "BLEND", Definition::EdgeBlend);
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

/// A hole whose axis line is read and whose entry is not lies on that line,
/// with no drilling direction.
#[test]
fn a_hole_axis_is_a_coincidence_and_no_direction() {
    use cadmpeg_ir::design::ops::dressup::HolePositions;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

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

/// The expression tree and the native evaluation survive a CADIR write.
#[test]
fn a_write_carries_the_owner_and_value_of_an_nx_expression() {
    use cadmpeg_ir::design::edit::{evaluate, Value};
    use cadmpeg_ir::design::expr::{Expression, Neutral};
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};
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
    let decoded = crate::NxCodec
        .decode(
            &mut std::io::Cursor::new(fixture),
            &DecodeOptions::default(),
        )
        .expect("synthetic NX part");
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
