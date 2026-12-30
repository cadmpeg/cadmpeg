// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::nonblank_literal;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::super::geometric_relationship::GeometricInputs;
use super::super::{codec_name, project, Inputs, Places};
use super::{carrier, definition, design, scope, Model, STREAM};
use crate::design::parameters::{Owner, Parameter, Value};
use crate::design_v11::parameters::OwnerPlace;
use crate::loss::F3dLossCode;
use crate::test_support::component_occurrence;
use crate::tree::operand_keys::OperandKeys;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::geometric_relationship::{
    DesignGeometricConstraint, DesignGeometricForm, DesignGeometricOperand,
    DesignGeometricRelationship, DesignGeometricSide,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

fn param_id(name: &str) -> ParameterId {
    ParameterId::mint(format!("f3d:design:parameter#{name}")).unwrap()
}

fn scalar_parameter(
    feature_id: &FeatureId,
    owner_index: u32,
    name: &str,
    value: f64,
    unit: &str,
    deps: Vec<ParameterId>,
) -> (Parameter, (String, OwnerPlace)) {
    let record = format!("{STREAM}:design-parameter#{owner_index}");
    let evaluated = FiniteReal::new(value).unwrap();
    let parameter = Parameter {
        id: param_id(name),
        record: record.clone(),
        owner: Owner::Feature(feature_id.clone()),
        ordinal: 0,
        name: name.to_owned(),
        expression: if unit.is_empty() {
            value.to_string()
        } else {
            format!("{value} {unit}")
        },
        value: Value::Number {
            value: evaluated,
            unit: Some(unit.to_owned()),
        },
        display: None,
        dependencies: deps,
        role: Some("Offset".to_owned()),
        host: None,
        comment: None,
        driven: None,
    };
    let place = OwnerPlace {
        list: (STREAM.to_owned(), 100),
        ordinal: 0,
        owner_index,
        evaluated,
    };
    (parameter, (record, place))
}

fn side(group: u32, group_selection: u32, position: [f64; 3]) -> DesignGeometricSide {
    DesignGeometricSide {
        group,
        group_selection,
        point: group + 10,
        point_selection: group_selection + 10,
        point_reference_type: 11,
        position,
    }
}

fn relationship_scope(
    ordinal: u32,
    payload: Option<DesignGeometricRelationship>,
) -> DesignParameterScope {
    let mut s = DesignParameterScope::try_empty(
        &scope(ordinal),
        DesignFeatureKind::GeometricRelationship,
        ordinal,
    )
    .unwrap();
    let mut draft_payload = payload;
    s.try_edit(|draft| {
        draft.byte_offset = 0;
        draft.frame_length = 600;
        draft.reference_count_offset = 9;
        draft.reference_members = ReferenceRun::unlocated(vec![1]);
        draft.paired_byte_offset = 600;
        draft.payload =
            cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::GeometricRelationship(
                draft_payload.take(),
            );
        draft.layout_fixture_references();
        draft.layout_fixture_tail();
    })
    .unwrap();
    s
}

struct GeometricModel {
    model: Model,
    carriers: Vec<DesignComponentOccurrence>,
}

impl GeometricModel {
    fn new() -> Self {
        let mut model = Model::new();
        let occ_a_carrier =
            component_occurrence(STREAM, 30, 130, "a0a0a0a0-1111-4222-8333-000000000001");
        let occ_b_carrier =
            component_occurrence(STREAM, 50, 150, "b0b0b0b0-1111-4222-8333-000000000002");
        model.occurrences[0].native_ref =
            cadmpeg_ir::native::native_record_id(occ_a_carrier.id.clone());
        model.occurrences[1].native_ref =
            cadmpeg_ir::native::native_record_id(occ_b_carrier.id.clone());
        Self {
            model,
            carriers: vec![occ_a_carrier, occ_b_carrier, carrier()],
        }
    }
}

fn run_projection(
    features: &mut [Feature],
    owner: &ProductDefinitionId,
    scopes: &[DesignParameterScope],
    stated: &[Parameter],
    places: &HashMap<String, OwnerPlace>,
    geom_model: &GeometricModel,
) -> Vec<LossNote> {
    let model = cadmpeg_ir::document::Model {
        product_definitions: geom_model.model.definitions.clone(),
        occurrences: geom_model.model.occurrences.clone(),
        ..cadmpeg_ir::document::Model::default()
    };
    let definitions = BTreeMap::from([(String::new(), definition("root"))]);
    let inputs = Inputs::new(
        &[],
        HashMap::new(),
        Places::new(
            &geom_model.model.definitions,
            &geom_model.model.occurrences,
            &OperandKeys::new(&geom_model.carriers, &[], scopes),
        ),
    )
    .with_geometric_relationships(GeometricInputs::new(
        scopes,
        &[],
        &geom_model.carriers,
        &model,
        stated,
        places,
        &definitions,
    ));
    let mut losses = Vec::new();
    project(features, owner, &inputs, &mut losses);
    losses
}

fn geometric_feature(key: &str, scope_ordinal: u32) -> Feature {
    let mut feature = design(key, FeatureOperation::unresolved(OperationFamily::Joint));
    feature.native_ref = cadmpeg_ir::native::native_record_id(scope(scope_ordinal));
    feature
}

#[test]
fn single_planar_geometric_relationship_projects_coincident_with_occurrence_contexts() {
    let geom_model = GeometricModel::new();
    let mut features = [geometric_feature("mate", 100)];
    let (param, (rec, place)) =
        scalar_parameter(&features[0].id, 301, "d1", 1.25, "cm", Vec::new());
    let relationship = DesignGeometricRelationship {
        operands: [
            DesignGeometricOperand {
                locator: 201,
                table: 211,
                occurrence_path: vec![30, 40],
                pose: Some([[1.0, 0.0, 0.0, 0.0]; 4]),
            },
            DesignGeometricOperand {
                locator: 202,
                table: 212,
                occurrence_path: vec![50],
                pose: None,
            },
        ],
        constraints: vec![DesignGeometricConstraint {
            relation: 300,
            form: DesignGeometricForm::Linear {
                code: 5,
                flipped: true,
            },
            owner: 301,
            sides: [
                side(400, 410, [1.0, 2.0, 3.0]),
                side(500, 510, [-0.5, 0.25, 4.0]),
            ],
        }],
    };
    let scopes = [relationship_scope(100, Some(relationship))];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[param],
        &HashMap::from([(rec, place)]),
        &geom_model,
    );
    assert_eq!(losses.len(), 2, "{losses:?}");
    assert_eq!(
        losses[1].code,
        F3dLossCode::FeatureDesignOperandNative.kind()
    );
    assert_eq!(
        losses[0].code,
        F3dLossCode::AssemblyGeometricAlignmentNative.kind()
    );
    let FeatureOperation::Joint(joint) = &features[0].definition.operation else {
        panic!("expected Joint: {:?}", features[0].definition.operation);
    };
    assert_eq!(joint.alignment, None);
    assert_eq!(
        joint.kind,
        JointKind::Coincident {
            offset: Some(Dimension::Negated(param_id("d1")))
        }
    );
    assert_eq!(
        joint.native_options.get(&codec_name("flipped").unwrap()),
        Some(&NativeOption::Bool(Dimension::Literal(true)))
    );
    assert_eq!(
        joint
            .source_settings
            .get(&codec_name("moved_operand").unwrap()),
        Some(&NativeOption::Integer(Dimension::Literal(0)))
    );
    let JointConnector::Entity(ref other_sel) = joint.connectors[0] else {
        panic!("expected Entity connector");
    };
    let Picks::Named(ref other_picks) = other_sel.picks else {
        panic!("expected Named picks");
    };
    let other_pick = &other_picks.as_slice()[0];
    assert_eq!(other_pick.target, PickTarget::Native { within: None });
    assert_eq!(
        other_pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![510])
    );
    assert_eq!(
        other_pick.context,
        Some(PickContext::Occurrence(super::path(&["b"])))
    );
    assert_eq!(
        other_pick
            .witness
            .as_ref()
            .unwrap()
            .point
            .unwrap()
            .coordinates()
            .map(FiniteReal::get),
        [-5.0, 2.5, 40.0]
    );

    let JointConnector::Entity(ref moved_sel) = joint.connectors[1] else {
        panic!("expected Entity connector");
    };
    let Picks::Named(ref moved_picks) = moved_sel.picks else {
        panic!("expected Named picks");
    };
    let moved_pick = &moved_picks.as_slice()[0];
    assert_eq!(
        moved_pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![410])
    );
    assert_eq!(
        moved_pick.context,
        Some(PickContext::Occurrence(super::path(&["a", "c"])))
    );
    assert_eq!(
        moved_pick
            .witness
            .as_ref()
            .unwrap()
            .point
            .unwrap()
            .coordinates()
            .map(FiniteReal::get),
        [10.0, 20.0, 30.0]
    );
}

#[test]
fn cylindrical_zero_nonzero_code6_and_angular_geometric_relationships_project_as_specified() {
    let geom_model = GeometricModel::new();
    let mut features = [
        geometric_feature("cyl_zero", 100),
        geometric_feature("cyl_nz", 101),
        geometric_feature("code6", 102),
        geometric_feature("angle", 103),
    ];
    let (p_zero, place_zero) = scalar_parameter(&features[0].id, 301, "z0", 0.0, "mm", Vec::new());
    let (p_nz, place_nz) = scalar_parameter(&features[1].id, 302, "nz", 0.5, "cm", Vec::new());
    let (p_c6, place_c6) = scalar_parameter(&features[2].id, 303, "c6", 0.2, "cm", Vec::new());
    let (p_ang, place_ang) = scalar_parameter(&features[3].id, 304, "a1", 0.785, "rad", Vec::new());
    let base_operands = [
        DesignGeometricOperand {
            locator: 201,
            table: 211,
            occurrence_path: vec![30],
            pose: None,
        },
        DesignGeometricOperand {
            locator: 202,
            table: 212,
            occurrence_path: vec![50],
            pose: Some([[1.0, 0.0, 0.0, 0.0]; 4]),
        },
    ];
    let mk_scope = |ord, form, owner| {
        relationship_scope(
            ord,
            Some(DesignGeometricRelationship {
                operands: base_operands.clone(),
                constraints: vec![DesignGeometricConstraint {
                    relation: owner - 1,
                    form,
                    owner,
                    sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
                }],
            }),
        )
    };
    let scopes = [
        mk_scope(
            100,
            DesignGeometricForm::Linear {
                code: 3,
                flipped: false,
            },
            301,
        ),
        mk_scope(
            101,
            DesignGeometricForm::Linear {
                code: 3,
                flipped: false,
            },
            302,
        ),
        mk_scope(
            102,
            DesignGeometricForm::Linear {
                code: 6,
                flipped: false,
            },
            303,
        ),
        mk_scope(103, DesignGeometricForm::Angular { word: 2 }, 304),
    ];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[p_zero, p_nz, p_c6, p_ang],
        &HashMap::from([place_zero, place_nz, place_c6, place_ang]),
        &geom_model,
    );
    assert_eq!(
        losses.iter().map(|l| l.code.clone()).collect::<Vec<_>>(),
        vec![
            F3dLossCode::AssemblyGeometricAlignmentNative.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
            F3dLossCode::AssemblyDesignJointUnprojected.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
            F3dLossCode::AssemblyDesignJointUnprojected.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
            F3dLossCode::AssemblyGeometricAngleSenseAssumed.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
        ]
    );
    let FeatureOperation::Joint(cyl_zero) = &features[0].definition.operation else {
        panic!("expected Joint");
    };
    assert_eq!(
        cyl_zero.kind,
        JointKind::Concentric {
            lock_rotation: None
        }
    );

    let FeatureOperation::Joint(cyl_nz) = &features[1].definition.operation else {
        panic!("expected Joint");
    };
    assert_eq!(
        cyl_nz.kind,
        JointKind::Native(nonblank_literal!("f3d:geometric_cylindrical_offset"))
    );
    assert_eq!(
        cyl_nz.native_options.get(&codec_name("offset").unwrap()),
        Some(&NativeOption::Length(Dimension::Parameter(param_id("nz"))))
    );

    let FeatureOperation::Joint(code6) = &features[2].definition.operation else {
        panic!("expected Joint");
    };
    assert_eq!(
        code6.kind,
        JointKind::Native(nonblank_literal!("f3d:geometric_linear_6"))
    );

    let FeatureOperation::Joint(ang) = &features[3].definition.operation else {
        panic!("expected Joint");
    };
    assert_eq!(
        ang.kind,
        JointKind::Angle {
            angle: Some(Dimension::Parameter(param_id("a1"))),
            limits: None,
        }
    );
    assert_eq!(ang.alignment, Some(Alignment::Opposed));
}

/// The one constraint `form` of value `value` between the occurrences `a` and
/// `b`, whose scope moves neither of them.
fn unmoved(
    form: DesignGeometricForm,
    value: f64,
    unit: &str,
    paths: [Vec<u32>; 2],
) -> (FeatureOperation, Vec<LossNote>) {
    let geom_model = GeometricModel::new();
    let mut features = [geometric_feature("unmoved", 100)];
    let (param, (rec, place)) =
        scalar_parameter(&features[0].id, 301, "u1", value, unit, Vec::new());
    let [first, second] = paths;
    let operand = |locator, occurrence_path| DesignGeometricOperand {
        locator,
        table: locator + 10,
        occurrence_path,
        pose: None,
    };
    let scopes = [relationship_scope(
        100,
        Some(DesignGeometricRelationship {
            operands: [operand(201, first), operand(202, second)],
            constraints: vec![DesignGeometricConstraint {
                relation: 300,
                form,
                owner: 301,
                sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
            }],
        }),
    )];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[param],
        &HashMap::from([(rec, place)]),
        &geom_model,
    );
    let [feature] = features;
    (feature.definition.operation, losses)
}

fn occurrences(operation: &FeatureOperation) -> [Option<PickContext>; 2] {
    let FeatureOperation::Joint(joint) = operation else {
        panic!("expected Joint: {operation:?}");
    };
    joint.connectors.each_ref().map(|connector| {
        let JointConnector::Entity(selection) = connector else {
            panic!("expected Entity");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected Named");
        };
        picks.as_slice()[0].context.clone()
    })
}

/// A scope that moves neither operand keeps the pick order. A zero angle holds
/// the outward normals of planar faces opposed. The same reference type names
/// cylindrical faces, so the loss names both, and only there.
#[test]
fn a_zero_angle_that_moves_neither_operand_projects_opposed_in_pick_order() {
    let angular = |word| DesignGeometricForm::Angular { word };
    let paths = || [vec![50], vec![30]];
    let (_, turned) = unmoved(angular(2), 30.0, "deg", paths());
    let (operation, losses) = unmoved(angular(2), 0.0, "deg", paths());
    for (losses, faces) in [(&losses, true), (&turned, false)] {
        assert_eq!(
            crate::test_support::loss_codes(losses),
            [
                F3dLossCode::AssemblyGeometricAngleSenseAssumed.kind(),
                F3dLossCode::FeatureDesignOperandNative.kind()
            ]
        );
        assert_eq!(losses[0].message.contains("cylindrical"), faces);
    }
    assert_eq!(
        occurrences(&operation),
        [&["b"][..], &["a"]].map(|path| Some(PickContext::Occurrence(super::path(path))))
    );
    let FeatureOperation::Joint(joint) = &operation else {
        panic!("expected Joint");
    };
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    assert!(joint.source_settings.is_empty());

    let (operation, losses) = unmoved(angular(1), 0.0, "deg", paths());
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [
            F3dLossCode::AssemblyGeometricAlignmentNative.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind()
        ]
    );
    let FeatureOperation::Joint(joint) = &operation else {
        panic!("expected Joint");
    };
    assert_eq!(joint.alignment, None);
}

/// The offset of a flipped planar constraint has its sign from the moved
/// operand. Without one the scope stays unresolved, except at a zero offset.
#[test]
fn a_flipped_offset_without_a_moved_operand_stays_unresolved() {
    let planar = |flipped, value| {
        let form = DesignGeometricForm::Linear { code: 5, flipped };
        unmoved(form, value, "mm", [vec![30], vec![50]]).0
    };
    assert!(matches!(
        planar(true, 5.0),
        FeatureOperation::Unresolved { .. }
    ));
    assert!(matches!(planar(true, 0.0), FeatureOperation::Joint(_)));
    assert!(matches!(planar(false, 5.0), FeatureOperation::Joint(_)));
}

#[test]
fn an_operand_whose_table_names_no_occurrence_is_charged() {
    let form = DesignGeometricForm::Linear {
        code: 5,
        flipped: false,
    };
    let (operation, losses) = unmoved(form, 5.0, "mm", [vec![30], Vec::new()]);
    assert_eq!(
        occurrences(&operation),
        [Some(PickContext::Occurrence(super::path(&["a"]))), None]
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [
            F3dLossCode::AssemblyGeometricAlignmentNative.kind(),
            F3dLossCode::AssemblyOperandDescentUnresolved.kind(),
            F3dLossCode::FeatureDesignOperandNative.kind(),
        ]
    );
}

#[test]
fn a_cylindrical_zero_offset_that_names_a_joint_operand_parameter_stays_native() {
    use crate::design_v11::tests::joint_origin_parameters::{joint, zero, ORIGIN};
    let geom_model = GeometricModel::new();
    let side = |at| side(at, at + 1, [0.0; 3]);
    let operand = |locator, record, pose| DesignGeometricOperand {
        locator,
        table: locator + 10,
        occurrence_path: vec![record],
        pose,
    };
    let relationship = relationship_scope(
        100,
        Some(DesignGeometricRelationship {
            operands: [
                operand(201, 30, None),
                operand(202, 50, Some([[1.0, 0.0, 0.0, 0.0]; 4])),
            ],
            constraints: vec![DesignGeometricConstraint {
                relation: 300,
                form: DesignGeometricForm::Linear {
                    code: 3,
                    flipped: false,
                },
                owner: 311,
                sides: [side(400), side(500)],
            }],
        }),
    );
    let mut origin =
        DesignParameterScope::try_empty(&scope(ORIGIN), DesignFeatureKind::JointOrigin, ORIGIN)
            .unwrap();
    crate::design::test_support::name_scope_references(&mut origin, [111]);
    let (parameters, owners): (Vec<_>, Vec<_>) = [
        zero(110, "OffsetX", "0.00 mm", ORIGIN, 0),
        zero(310, "Offset", "d110", 100, 0),
    ]
    .into_iter()
    .unzip();
    let kind = |scopes: &[DesignParameterScope]| {
        let timelines = crate::design::test_support::synthetic_feature_timelines(
            &scopes
                .iter()
                .filter(|scope| scope.record_index != ORIGIN)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let stated = crate::design::parameters::read(
            &crate::design::parameters::Inputs {
                parameters: &parameters,
                owners: &owners,
                scopes,
                ordinals: crate::design::features::ordinals(scopes, &timelines),
                ..Default::default()
            },
            &mut Vec::new(),
        );
        let mut feature = geometric_feature("cylinder", 100);
        feature.id = crate::record_ids::neutral_feature_id(&relationship);
        let mut features = [feature];
        let losses = run_projection(
            &mut features,
            &definition("root"),
            scopes,
            &stated,
            &crate::design_v11::parameters::owner_places(&owners, &parameters),
            &geom_model,
        );
        let [Feature { definition, .. }] = features;
        let FeatureOperation::Joint(joint) = definition.operation else {
            panic!("a joint")
        };
        let offset = joint
            .native_options
            .get(&codec_name("offset").unwrap())
            .cloned();
        (joint.kind, offset, crate::test_support::loss_codes(&losses))
    };
    let offset = crate::record_ids::neutral_parameter_id(&parameters[1]);
    assert_eq!(
        kind(&[joint(), relationship.clone(), origin.clone()]),
        (
            JointKind::Native(nonblank_literal!("f3d:geometric_cylindrical_offset")),
            Some(NativeOption::Length(Dimension::Parameter(offset))),
            vec![
                F3dLossCode::AssemblyDesignJointUnprojected.kind(),
                F3dLossCode::FeatureDesignOperandNative.kind()
            ]
        )
    );
    assert_eq!(
        kind(&[relationship.clone(), origin]),
        (
            JointKind::Concentric {
                lock_rotation: None
            },
            None,
            vec![
                F3dLossCode::AssemblyGeometricAlignmentNative.kind(),
                F3dLossCode::FeatureDesignOperandNative.kind()
            ]
        )
    );
}

#[test]
fn unresolved_occurrence_path_leaves_context_none_with_descent_loss() {
    let geom_model = GeometricModel::new();
    let mut features = [geometric_feature("missing_occ", 100)];
    let (param, (rec, place)) =
        scalar_parameter(&features[0].id, 301, "a1", 0.0, "rad", Vec::new());
    let relationship = DesignGeometricRelationship {
        operands: [
            DesignGeometricOperand {
                locator: 201,
                table: 211,
                occurrence_path: vec![999],
                pose: Some([[1.0, 0.0, 0.0, 0.0]; 4]),
            },
            DesignGeometricOperand {
                locator: 202,
                table: 212,
                occurrence_path: vec![50],
                pose: None,
            },
        ],
        constraints: vec![DesignGeometricConstraint {
            relation: 300,
            form: DesignGeometricForm::Angular { word: 2 },
            owner: 301,
            sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
        }],
    };
    let scopes = [relationship_scope(100, Some(relationship))];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[param],
        &HashMap::from([(rec, place)]),
        &geom_model,
    );
    assert!(losses
        .iter()
        .any(|l| l.code == F3dLossCode::AssemblyOperandDescentUnresolved.kind()));
    let FeatureOperation::Joint(joint) = &features[0].definition.operation else {
        panic!("expected Joint");
    };
    let JointConnector::Entity(ref moved_sel) = joint.connectors[1] else {
        panic!("expected Entity");
    };
    let Picks::Named(ref picks) = moved_sel.picks else {
        panic!("expected Named");
    };
    assert_eq!(picks.as_slice()[0].context, None);
}

#[test]
fn an_unplaced_geometric_relationship_component_is_charged_once() {
    for owner_count in [0, 1, 2] {
        let mut geom_model = GeometricModel::new();
        for name in ["own", "own-second"].into_iter().take(owner_count) {
            let id = super::occurrence(name);
            geom_model.model.definitions[0].occurrences.push(id.clone());
            geom_model
                .model
                .occurrences
                .push(cadmpeg_ir::products::Occurrence::new(
                    id,
                    definition("unplaced"),
                    None,
                ));
        }
        let mut features = [geometric_feature("context", 100)];
        features[0].component = Some(definition("unplaced"));
        let (param, (rec, place)) =
            scalar_parameter(&features[0].id, 301, "angle", 0.0, "rad", Vec::new());
        let relationship = DesignGeometricRelationship {
            operands: [30, 50].map(|record| DesignGeometricOperand {
                locator: record + 1,
                table: record + 2,
                occurrence_path: vec![record],
                pose: (record == 30).then(|| cadmpeg_ir::transform::Transform::identity().rows()),
            }),
            constraints: vec![DesignGeometricConstraint {
                relation: 300,
                form: DesignGeometricForm::Angular { word: 2 },
                owner: 301,
                sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
            }],
        };
        let scopes = [relationship_scope(100, Some(relationship))];
        let losses = run_projection(
            &mut features,
            &definition("root"),
            &scopes,
            &[param],
            &HashMap::from([(rec, place)]),
            &geom_model,
        );
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [
                Some(F3dLossCode::AssemblyGeometricAngleSenseAssumed.kind()),
                (owner_count != 1).then_some(F3dLossCode::AssemblyOperandDescentUnresolved.kind()),
                Some(F3dLossCode::FeatureDesignOperandNative.kind()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
            "{owner_count}"
        );
        assert_eq!(features[0].component, Some(definition("unplaced")));
        let joint = super::the_joint(&features[0]);
        assert_eq!(
            joint.kind,
            JointKind::Angle {
                angle: Some(Dimension::Parameter(param_id("angle"))),
                limits: None,
            }
        );
        for (connector, target) in joint.connectors.iter().zip(["b", "a"]) {
            let JointConnector::Entity(selection) = connector else {
                panic!("an entity connector")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("named picks")
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick")
            };
            assert_eq!(
                pick.context,
                Some(PickContext::InContext {
                    assembly: cadmpeg_ir::design::selection::DefinitionRef::new(definition("root")),
                    own: (owner_count == 1).then(|| super::path(&["own"])),
                    target: Some(super::path(&[target])),
                })
            );
        }
    }
}

#[test]
fn projected_geometric_relationships_pass_cadir_neutral_validation() {
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
    use cadmpeg_ir::design::ids::ContainerId;
    use cadmpeg_ir::design::refs::{Member, Position};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::document::CadIr;

    let geom_model = GeometricModel::new();
    let mut features = [
        geometric_feature("ang", 101),
        geometric_feature("conc", 102),
        geometric_feature("mate", 100),
        geometric_feature("multi", 103),
    ];
    let (p_ang, pl_ang) = scalar_parameter(&features[0].id, 302, "a1", 0.5, "rad", Vec::new());
    let (p_conc, pl_conc) = scalar_parameter(&features[1].id, 303, "z0", 0.0, "mm", Vec::new());
    let (p_len, pl_len) = scalar_parameter(&features[2].id, 301, "d1", 1.25, "cm", Vec::new());
    let (p_m0, pl_m0) = scalar_parameter(&features[3].id, 304, "m0", 1.0, "cm", Vec::new());
    let operands = [
        DesignGeometricOperand {
            locator: 201,
            table: 211,
            occurrence_path: vec![30],
            pose: Some([[1.0, 0.0, 0.0, 0.0]; 4]),
        },
        DesignGeometricOperand {
            locator: 202,
            table: 212,
            occurrence_path: vec![50],
            pose: None,
        },
    ];
    let scopes = [
        relationship_scope(
            100,
            Some(DesignGeometricRelationship {
                operands: operands.clone(),
                constraints: vec![DesignGeometricConstraint {
                    relation: 300,
                    form: DesignGeometricForm::Linear {
                        code: 5,
                        flipped: false,
                    },
                    owner: 301,
                    sides: [side(400, 410, [1.0, 0.0, 0.0]), side(500, 510, [0.0; 3])],
                }],
            }),
        ),
        relationship_scope(
            101,
            Some(DesignGeometricRelationship {
                operands: operands.clone(),
                constraints: vec![DesignGeometricConstraint {
                    relation: 320,
                    form: DesignGeometricForm::Angular { word: 2 },
                    owner: 302,
                    sides: [side(401, 411, [0.0; 3]), side(501, 511, [0.0; 3])],
                }],
            }),
        ),
        relationship_scope(
            102,
            Some(DesignGeometricRelationship {
                operands: operands.clone(),
                constraints: vec![DesignGeometricConstraint {
                    relation: 340,
                    form: DesignGeometricForm::Linear {
                        code: 3,
                        flipped: false,
                    },
                    owner: 303,
                    sides: [side(402, 412, [0.0; 3]), side(502, 512, [0.0; 3])],
                }],
            }),
        ),
        relationship_scope(
            103,
            Some(DesignGeometricRelationship {
                operands,
                constraints: vec![
                    DesignGeometricConstraint {
                        relation: 360,
                        form: DesignGeometricForm::Linear {
                            code: 5,
                            flipped: false,
                        },
                        owner: 304,
                        sides: [side(403, 413, [0.0; 3]), side(503, 513, [0.0; 3])],
                    },
                    DesignGeometricConstraint {
                        relation: 380,
                        form: DesignGeometricForm::Angular { word: 2 },
                        owner: 305,
                        sides: [side(404, 414, [0.0; 3]), side(504, 514, [0.0; 3])],
                    },
                ],
            }),
        ),
    ];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[p_ang.clone(), p_conc.clone(), p_len.clone(), p_m0.clone()],
        &HashMap::from([pl_ang, pl_conc, pl_len, pl_m0]),
        &geom_model,
    );
    assert_eq!(losses.len(), 7, "{losses:?}");

    let mut ir = CadIr::empty();
    ir.model.product_definitions = geom_model.model.definitions;
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.occurrences = geom_model.model.occurrences;
    for occ in &mut ir.model.occurrences {
        occ.native_ref = None;
    }
    ir.model.occurrences.sort_by(|a, b| a.id.cmp(&b.id));

    let container_id = ContainerId::mint("f3d:design:container#root").unwrap();
    let members: Vec<Member> = features
        .iter()
        .map(|f| Member::Feature(f.id.clone()))
        .collect();
    let last_member = members.last().unwrap().clone();
    ir.design.containers.push(Container::Ordered {
        id: container_id.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        definition: definition("root"),
        roots: vec![container_id],
        active_configuration: None,
        active_arrangements: std::collections::BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState::new(
            Position::After(last_member),
            EvaluationStatus::Current,
        )],
        unproduced: std::collections::BTreeSet::new(),
        unstated: None,
    });
    let mut param_losses = Vec::new();
    let places = HashMap::new();
    let defs = BTreeMap::from([(String::new(), definition("root"))]);
    let feat_ids = features
        .iter()
        .map(|f| f.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    ir.design.parameters = crate::design_v11::parameters::project(
        &[p_ang, p_conc, p_len, p_m0],
        &places,
        &defs,
        &std::collections::BTreeSet::new(),
        &feat_ids,
        &mut param_losses,
    );
    assert!(param_losses.is_empty(), "{param_losses:?}");
    for p in &mut ir.design.parameters {
        p.native_ref = None;
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    for f in &mut features {
        f.native_ref = None;
    }
    ir.design.features = features.to_vec();
    ir.design.features.sort_by(|a, b| a.id.cmp(&b.id));

    let report = cadmpeg_check::validate::validate_neutral(&ir).expect("validation runs");
    assert!(report.is_ok(), "unexpected findings: {report:#?}");
}

#[test]
fn incomplete_owner_chain_is_not_indexed_as_root_path() {
    let mut geom_model = GeometricModel::new();
    // Make parent occurrence `a` belong to another stream so child `c` in STREAM
    // has an incomplete owner chain.
    let other_stream = "f3d:FusionAssetName[Other]/Design2/BulkStream.dat";
    let foreign_parent = component_occurrence(
        other_stream,
        30,
        130,
        "a0a0a0a0-1111-4222-8333-000000000001",
    );
    geom_model.model.occurrences[0].native_ref =
        cadmpeg_ir::native::native_record_id(foreign_parent.id.clone());
    geom_model.carriers[0] = foreign_parent;

    let mut features = [geometric_feature("child_mate", 100)];
    let (param, (rec, place)) =
        scalar_parameter(&features[0].id, 301, "a1", 0.0, "rad", Vec::new());
    let relationship = DesignGeometricRelationship {
        operands: [
            DesignGeometricOperand {
                locator: 201,
                table: 211,
                occurrence_path: vec![40],
                pose: Some([[1.0, 0.0, 0.0, 0.0]; 4]),
            },
            DesignGeometricOperand {
                locator: 202,
                table: 212,
                occurrence_path: vec![50],
                pose: None,
            },
        ],
        constraints: vec![DesignGeometricConstraint {
            relation: 300,
            form: DesignGeometricForm::Angular { word: 2 },
            owner: 301,
            sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
        }],
    };
    let scopes = [relationship_scope(100, Some(relationship))];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[param],
        &HashMap::from([(rec, place)]),
        &geom_model,
    );
    assert!(
        losses
            .iter()
            .any(|l| l.code == F3dLossCode::AssemblyOperandDescentUnresolved.kind()),
        "expected unresolved loss for incomplete owner chain, got {losses:?}"
    );
    let joint = super::the_joint(&features[0]);
    let JointConnector::Entity(ref moved_sel) = joint.connectors[1] else {
        panic!("expected Entity");
    };
    let Picks::Named(ref picks) = moved_sel.picks else {
        panic!("expected Named");
    };
    assert_eq!(picks.as_slice()[0].context, None);
}
