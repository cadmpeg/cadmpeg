// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::parameters::DesignConfiguration as LegacyConfiguration;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::tree::TreeChildren;
use cadmpeg_ir::features::{
    FeatureContent, FeatureDefinition as LegacyDefinition, FeatureId, ParameterId,
    SketchFeatureBinding,
};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::topology::{Body, BodyKind};

use super::*;

fn feature(key: &str, ordinal: u64, operation: LegacyOperation) -> LegacyFeature {
    LegacyFeature {
        product_definition: None,
        id: FeatureId::mint(format!("nx:feature-history:feature#{key}")).expect("id"),
        ordinal,
        name: Some("SKETCH".to_owned()),
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: Some("SKETCH".to_owned()),
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(LegacyDefinition::Operation(operation)),
        native_ref: None,
    }
}

fn sketch() -> LegacyOperation {
    LegacyOperation::Sketch {
        sketch: SketchFeatureBinding::Unresolved,
    }
}

#[test]
fn extrude_preserves_native_profile_and_output() {
    use cadmpeg_ir::design::options::{BodyForm, Boolean};
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::features::extents::{
        ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination,
    };
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};

    let source = feature(
        "extrude",
        1,
        LegacyOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Native("nx:profile#1".to_owned())),
            direction: ExtrudeDirection::Unresolved {},
            start: ExtrudeStart::Unresolved {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Unresolved {},
                    draft: None,
                },
            },
            op: BooleanOp::NewBody,
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        },
    );
    let FeatureOperation::Extrude(projected) = operation(&source).unwrap() else {
        panic!("extrude")
    };
    assert!(matches!(projected.profile.picks, Picks::Unread));
    assert_eq!(
        projected.profile.native.unwrap().as_slice()[0].as_str(),
        "nx:profile#1"
    );
    assert_eq!(projected.output.body, Some(BodyForm::Solid));
    assert_eq!(projected.output.boolean, Some(Boolean::NewBody));
    assert!(projected.direction.is_none());
    assert!(projected.span.is_none());
}

#[test]
fn combine_preserves_operation_and_input_local_selections() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
    use cadmpeg_ir::features::CombineOperands;

    let target = BodySelection::Native("nx:target#1".to_owned());
    let tools = BodySelection::local(
        vec!["nx:body#2".to_owned(), "nx:body#3".to_owned()],
        "nx:tools#1".to_owned(),
    )
    .unwrap();
    let mut ir = CadIr::empty();
    ir.model.features.push(feature(
        "combine",
        1,
        LegacyOperation::Combine {
            operands: CombineOperands::new(target, tools).unwrap(),
            op: BooleanKind::Cut,
            keep_tools: false,
            destination: CombineDestination::TargetComponent,
        },
    ));
    project_ir(&mut ir);
    let FeatureOperation::Combine(combine) = &ir.design.features[0].definition.operation else {
        panic!("combine")
    };
    assert_eq!(combine.op, Some(BooleanOp::Cut));
    assert_eq!(
        combine
            .target
            .as_ref()
            .unwrap()
            .native
            .as_ref()
            .unwrap()
            .as_slice(),
        ["nx:target#1"]
    );
    assert!(matches!(&combine.tools.picks, Picks::Named(members) if members.as_slice().len() == 2));
    assert_eq!(
        combine.tools.native.as_ref().unwrap().as_slice(),
        ["nx:tools#1"]
    );
    assert_eq!(combine.tools_after, Some(ToolDisposition::Consumed));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn combine_with_current_tool_leaves_disposition_unstated_and_charges_loss() {
    use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
    use cadmpeg_ir::features::CombineOperands;

    let tool = body("tool");
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(tool.clone());
    ir.model.features.push(feature(
        "combine",
        1,
        LegacyOperation::Combine {
            operands: CombineOperands::new(
                BodySelection::Native("nx:target#1".to_owned()),
                BodySelection::Resolved {
                    bodies: vec![tool.id].try_into().unwrap(),
                    native: "nx:tools#1".to_owned(),
                },
            )
            .unwrap(),
            op: BooleanKind::Cut,
            keep_tools: false,
            destination: CombineDestination::TargetComponent,
        },
    ));
    let (_, losses) = project_charging(&mut ir);
    let FeatureOperation::Combine(combine) = &ir.design.features[0].definition.operation else {
        panic!("combine")
    };
    assert!(combine.tools_after.is_none());
    assert!(losses.iter().any(|loss| loss.code
        == NxLossCode::CombineToolDispositionUnresolved.kind()
        && loss.message.contains("nx:feature-history:feature#combine")));
}

fn equations() -> LegacyOperation {
    LegacyOperation::TreeNode {
        role: FeatureTreeNodeRole::Equations,
        children: TreeChildren::default(),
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
        native_ref: None,
        unstated: None,
    }
}

fn configuration(ordinal: u32, name: &str, active: bool) -> LegacyConfiguration {
    LegacyConfiguration {
        id: cadmpeg_ir::features::ConfigurationId::mint(format!(
            "nx:arrangements:arrangement#{ordinal}"
        ))
        .expect("id"),
        ordinal,
        active,
        source_index: Some(ordinal),
        name: Some(name.to_owned()),
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::new(),
        native_ref: None,
    }
}

/// Projects `ir` and returns whether the root definition was stated.
fn project_ir(ir: &mut CadIr) -> bool {
    project_charging(ir).0
}

/// Projects `ir` and returns whether the root definition was stated, and
/// the losses the projection charges.
fn project_charging(ir: &mut CadIr) -> (bool, Vec<LossNote>) {
    let (definition, minted) = root_definition(ir).expect("root definition");
    let mut losses = Vec::new();
    project(ir, definition, &mut losses).expect("projection");
    (minted, losses)
}

fn base_feature(key: &str, ordinal: u64) -> LegacyFeature {
    feature(
        key,
        ordinal,
        LegacyOperation::BaseFeature {
            bodies: BodySelection::Resolved {
                bodies: DistinctMembers::try_from(vec![body("1").id]).unwrap(),
                native: "nx:segment-body-bindings".to_owned(),
            },
        },
    )
}

fn install_expressions(ir: &mut CadIr, rows: &[(&str, &str, &str, Option<&str>)]) {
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
        .namespace_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(&ctx, "expressions", &records)
        .unwrap();
}

fn install_uses(ir: &mut CadIr, uses: &[(&str, &str, &str)]) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let records = uses
        .iter()
        .map(|(id, operation, expression)| {
            json!({
                "id": id,
                "operation_label": operation,
                "expression": expression,
                "bindings": ["binding"],
                "source_offsets": [1],
            })
        })
        .collect::<Vec<_>>();
    ir.native
        .namespace_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(&ctx, "feature_parameter_uses", &records)
        .unwrap();
}

fn design_findings(ir: &CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir, Vec::new())
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn history_is_one_timeline_in_construction_order() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    let mut suppressed = feature("b", 2, sketch());
    suppressed.suppressed = Some(false);
    ir.model.features = vec![
        suppressed,
        feature("a", 1, sketch()),
        feature("equations", 0, equations()),
    ];
    let minted = project_ir(&mut ir);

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
            "nx:feature-history:feature#a",
            "nx:feature-history:feature#b"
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
    assert_eq!(
        ir.design.features[1].suppressed,
        Some(Dimension::Literal(false))
    );
    assert_eq!(ir.design.features[0].suppressed, None);
    assert_eq!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Sketch
        }
    );
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one root definition");
    };
    assert!(definition.is_root());
    assert_eq!(definition.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(definition.bodies, [body("1").id, body("2").id]);
    assert!(minted);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_part_with_no_history_and_no_scope_record_states_no_design_records() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    ir.model.features = vec![
        feature("equations", 0, equations()),
        base_feature("initial-bodies", 1),
    ];
    let minted = project_ir(&mut ir);
    assert_eq!(
        json::to_value(&ir.design).unwrap(),
        json::to_value(&CadIr::empty().design).unwrap()
    );
    assert!(minted);
    assert_eq!(
        ir.model.product_definitions[0].bodies,
        [body("1").id, body("2").id]
    );
}

#[test]
fn a_part_with_no_history_states_its_expressions_and_arrangements() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1"), body("2")];
    ir.model.features = vec![
        feature("equations", 0, equations()),
        base_feature("initial-bodies", 1),
    ];
    install_expressions(&mut ir, &[("p1", "p1", "10", None)]);
    ir.model.configurations = vec![
        configuration(0, "Default", true),
        configuration(1, "Open", false),
    ];
    project_ir(&mut ir);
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
    let owner = feature("owner", 0, sketch());
    let expected = owner.id.clone();
    ir.model.features.push(owner);
    install_expressions(&mut ir, &[("p1", "p1", "10", Some(expected.as_str()))]);
    project_ir(&mut ir);
    assert_eq!(
        ir.design.parameters[0].owner,
        Some(ParameterOwner::Feature(expected))
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn native_operation_binds_consumed_expression_and_charges_omissions() {
    use cadmpeg_ir::design::options::NativeOption;

    let mut source = feature(
        "blend",
        0,
        LegacyOperation::Native {
            kind: "BLEND".into(),
            parameters: BTreeMap::from([
                (cadmpeg_core::nonblank_literal!("radius"), "10".to_owned()),
                (cadmpeg_core::nonblank_literal!("missing"), "3".to_owned()),
            ]),
        },
    );
    source.source_properties.insert(
        cadmpeg_core::nonblank_literal!("native_record"),
        "record".to_owned(),
    );
    let mut ir = CadIr::empty();
    ir.model.features.push(source);
    install_expressions(&mut ir, &[("p1", "radius", "10", None)]);
    install_uses(
        &mut ir,
        &[(
            "nx:feature-history:parameter-use#blend-p1",
            "nx:feature-history:operation-label#blend",
            "nx:om-entry-0:expression#p1",
        )],
    );
    let (_, losses) = project_charging(&mut ir);
    let feature = &ir.design.features[0];
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("native")
    };
    assert_eq!(
        native_options["nx:feature-history:parameter-use#blend-p1"],
        NativeOption::Length(Dimension::Parameter(ir.design.parameters[0].id.clone()))
    );
    assert_eq!(native_options.len(), 1);
    let omitted = losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::FeatureNativeValueOmitted.kind())
        .collect::<Vec<_>>();
    assert_eq!(omitted.len(), 1);
    assert!(omitted
        .iter()
        .all(|loss| loss.message.contains(feature.id.as_str())));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn two_uses_of_one_name_bind_by_consumer_id() {
    use cadmpeg_ir::design::options::NativeOption;

    let source = feature(
        "blend",
        0,
        LegacyOperation::Native {
            kind: "BLEND".into(),
            parameters: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("radius"),
                "10".to_owned(),
            )]),
        },
    );
    let mut ir = CadIr::empty();
    ir.model.features.push(source);
    install_expressions(
        &mut ir,
        &[("p1", "radius", "10", None), ("p2", "radius", "10", None)],
    );
    install_uses(
        &mut ir,
        &[
            (
                "nx:feature-history:parameter-use#blend-p1",
                "nx:feature-history:operation-label#blend",
                "nx:om-entry-0:expression#p1",
            ),
            (
                "nx:feature-history:parameter-use#blend-p2",
                "nx:feature-history:operation-label#blend",
                "nx:om-entry-0:expression#p2",
            ),
        ],
    );
    let (_, losses) = project_charging(&mut ir);
    let feature = &ir.design.features[0];
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("native")
    };
    let parameter = |key: &str| {
        Dimension::Parameter(ParameterId::mint(format!("nx:om-entry-0:parameter#{key}")).unwrap())
    };
    assert_eq!(
        native_options["nx:feature-history:parameter-use#blend-p1"],
        NativeOption::Length(parameter("p1"))
    );
    assert_eq!(
        native_options["nx:feature-history:parameter-use#blend-p2"],
        NativeOption::Length(parameter("p2"))
    );
    assert!(losses
        .iter()
        .all(|loss| loss.code != NxLossCode::FeatureNativeValueOmitted.kind()));
}

#[test]
fn an_unnamed_record_charges_a_loss_naming_it() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    let mut unnamed = configuration(1, "Open", false);
    unnamed.name = None;
    ir.model.configurations = vec![
        configuration(0, "Default", true),
        unnamed,
        configuration(2, " ", false),
    ];
    install_expressions(&mut ir, &[("p1", "p1", "10", None), ("p2", "", "10", None)]);
    let (_, losses) = project_charging(&mut ir);
    assert_eq!(ir.design.arrangements.len(), 3);
    assert_eq!(
        ir.design
            .arrangements
            .iter()
            .map(|arrangement| {
                arrangement
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
            })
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
        [(
            NxLossCode::ParameterUnnamed.kind(),
            "NX expression nx:om-entry-0:parameter#p2 stores a blank name and has no design record."
        )]
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_part_whose_only_expression_is_unnamed_states_no_scope() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    install_expressions(&mut ir, &[("p1", "", "10", None)]);
    let (_, losses) = project_charging(&mut ir);
    assert!(ir.design.scopes.is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn the_retained_history_input_is_no_member() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    ir.model.features = vec![
        feature(
            "initial-bodies",
            0,
            LegacyOperation::BaseFeature {
                bodies: BodySelection::Resolved {
                    bodies: DistinctMembers::try_from(vec![body("1").id]).unwrap(),
                    native: "nx:segment-body-bindings".to_owned(),
                },
            },
        ),
        feature("a", 1, sketch()),
    ];
    project_ir(&mut ir);
    let ids = ir
        .design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["nx:feature-history:feature#a"]);
    assert_eq!(ir.design.scopes[0].current[0].bodies, [body("1").id]);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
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
    ir.model.features = vec![feature("a", 0, sketch())];
    let minted = project_ir(&mut ir);
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.design.scopes[0].definition.as_str(), ASSEMBLY_ROOT);
    assert!(!minted);
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn arrangements_are_positional_and_the_active_one_is_in_force() {
    let mut ir = CadIr::empty();
    ir.model.configurations = vec![
        configuration(0, "Default", false),
        configuration(1, "Open", true),
    ];
    ir.model.features = vec![feature("a", 0, sketch())];
    project_ir(&mut ir);
    let names = ir
        .design
        .arrangements
        .iter()
        .map(|arrangement| {
            (
                arrangement.id.as_str(),
                arrangement
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str),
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
        ir.design.scopes[0]
            .active_arrangements
            .iter()
            .map(ArrangementId::as_str)
            .collect::<Vec<_>>(),
        ["nx:arrangements:arrangement#1"]
    );
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

/// Each arrangement restates the configuration it is minted from, except
/// its position among the part's configurations, which no design record
/// orders. A blank configuration name is not an arrangement name.
#[test]
fn each_arrangement_restates_its_configuration() {
    let mut ir = CadIr::empty();
    ir.model.configurations = vec![
        configuration(0, "Default", true),
        configuration(1, " ", false),
    ];
    ir.model.features = vec![feature("a", 0, sketch())];
    project_ir(&mut ir);
    let restating = ir
        .model
        .restated()
        .get("nx:arrangements:arrangement#0")
        .expect("restated");
    let by = Restater::Record("nx:arrangements:arrangement#0".to_owned());
    assert_eq!(
        restating.cut_by(|restater| restater == &by),
        Some(BTreeSet::from(["ordinal"]))
    );
    let blank = ir
        .model
        .restated()
        .get("nx:arrangements:arrangement#1")
        .expect("the blank name is restated");
    let by = Restater::Record("nx:arrangements:arrangement#1".to_owned());
    assert_eq!(
        blank.cut_by(|restater| restater == &by),
        Some(BTreeSet::from(["name", "ordinal"]))
    );
}

#[test]
fn operations_keep_their_family_or_their_nx_kind() {
    let mut native = feature(
        "native",
        0,
        LegacyOperation::Native {
            kind: "TUBE".into(),
            parameters: BTreeMap::new(),
        },
    );
    native.source_tag = Some("TUBE".to_owned());
    assert_eq!(
        operation(&native).unwrap(),
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("nx:TUBE"),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }
    );
    let datum = feature(
        "datum",
        0,
        LegacyOperation::Unresolved {
            family: UnresolvedFamily::DatumCoordinateSystem,
        },
    );
    assert_eq!(
        operation(&datum).unwrap(),
        FeatureOperation::Unresolved {
            family: OperationFamily::Datum
        }
    );
    let base = feature(
        "base",
        0,
        LegacyOperation::BaseFeature {
            bodies: BodySelection::Resolved {
                bodies: DistinctMembers::try_from(vec![body("1").id]).unwrap(),
                native: "nx:segment-body-bindings".to_owned(),
            },
        },
    );
    assert_eq!(
        operation(&base).unwrap(),
        FeatureOperation::Stored {
            bodies: Some(vec![body("1").id]),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
        }
    );
    let mut extract = feature(
        "extract",
        0,
        LegacyOperation::Unresolved {
            family: UnresolvedFamily::ExtractFace,
        },
    );
    extract.source_tag = Some("EXTRACT_FACE".to_owned());
    assert_eq!(
        operation(&extract).unwrap(),
        FeatureOperation::Unresolved {
            family: OperationFamily::Extract
        }
    );
    let mut snapshot = feature(
        "snapshot",
        0,
        LegacyOperation::BaseFeature {
            bodies: BodySelection::Unresolved,
        },
    );
    snapshot.source_tag = Some("MASTER SNAPSHOT BODY".to_owned());
    assert_eq!(
        operation(&snapshot).unwrap(),
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("nx:MASTER SNAPSHOT BODY"),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }
    );
}

fn wave_face_link(outputs: Vec<BodyId>) -> LegacyFeature {
    let mut link = feature(
        "link",
        0,
        LegacyOperation::Unresolved {
            family: UnresolvedFamily::LinkedFace,
        },
    );
    link.source_tag = Some("LINKED_FACE".to_owned());
    link.evaluation = FeatureEvaluation::new(
        link.evaluation.definition().clone(),
        DistinctMembers::try_from(outputs).unwrap(),
    );
    link
}

#[test]
fn a_wave_face_link_is_a_linked_stored_copy() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies = vec![body("1")];
    ir.model.features = vec![wave_face_link(vec![body("1").id])];
    project_ir(&mut ir);
    let [feature] = ir.design.features.as_slice() else {
        panic!("one feature");
    };
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        tessellations,
        origin: StoredOrigin::Linked(link),
    } = &feature.definition.operation
    else {
        panic!("a linked stored copy");
    };
    assert_eq!(bodies, &[body("1").id]);
    assert!(tessellations.is_empty());
    assert_eq!(json::to_value(link).unwrap(), cadmpeg_core::json!({}));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
}

#[test]
fn a_wave_face_link_with_unresolved_bodies_keeps_its_nx_kind() {
    assert_eq!(
        operation(&wave_face_link(Vec::new())).unwrap(),
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("nx:LINKED_FACE"),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }
    );
}

/// The fields a CADIR write of `ir` names for the model parameter `id`:
/// none where it carries the parameter whole.
fn parameter_charge(ir: &CadIr, id: &str) -> Vec<String> {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};

    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer drops what it cannot write");
    let Some(loss) = plan.report().losses.iter().find(|loss| {
        loss.code.local_code() == "arena.omitted"
            && loss.message.contains("model arena `parameters`")
    }) else {
        return Vec::new();
    };
    let (omitted, part) = loss
        .message
        .split_once(" stated in part: ")
        .unwrap_or((loss.message.as_str(), ""));
    assert!(
        !omitted.split([' ', ',']).any(|token| token == id),
        "{}",
        loss.message
    );
    part.split_once(&format!("{id} ("))
        .and_then(|(_, fields)| fields.split_once(')'))
        .map(|(fields, _)| fields.split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
}

/// An NX expression is a user parameter of the part (§5.12) and states no
/// value NX does not store, so its design parameter has no owner and a
/// formula of references has no cache; the design still holds the
/// expression table as its owner and the value its tree evaluates to, and
/// a CADIR write names neither.
#[test]
fn a_write_carries_the_owner_and_value_of_an_nx_expression() {
    use cadmpeg_ir::design::edit::{evaluate, Value};
    use cadmpeg_ir::design::expr::{Expression, Neutral};
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::features::parameters::ParameterValue as ModelValue;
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
    let model = |name: &str| {
        ir.model
            .parameters
            .iter()
            .find(|parameter| parameter.name == name)
            .expect("model parameter")
    };
    let legacy_sum = model("p103");
    assert!(legacy_sum.owner.is_some());
    assert!(matches!(legacy_sum.value, Some(ModelValue::Length(value)) if value.get() == 25.0));
    let sum = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == legacy_sum.id)
        .expect("design parameter");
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
                    value: value.get(),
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
            value: 25.0,
            quantity: cadmpeg_ir::design::units::Quantity::LENGTH,
        }
    );
    for name in ["p101", "p102", "p103"] {
        let charge = parameter_charge(ir, model(name).id.as_str());
        assert!(
            !charge
                .iter()
                .any(|field| field == "owner" || field == "value"),
            "{name}: {charge:?}"
        );
    }
}
