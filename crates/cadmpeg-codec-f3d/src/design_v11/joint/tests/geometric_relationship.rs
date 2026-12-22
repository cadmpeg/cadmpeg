// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::nonblank_literal;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::super::geometric_relationship::GeometricInputs;
use super::super::{codec_name, project, Inputs, Places};
use super::{carrier, definition, design, scope, Model, STREAM};
use crate::design::assembly::operand_keys::OperandKeys;
use crate::design::parameters::{Owner, Parameter, Value};
use crate::design_v11::parameters::OwnerPlace;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::feature::geometric_relationship::{
    DesignGeometricConstraint, DesignGeometricForm, DesignGeometricOperand,
    DesignGeometricRelationship, DesignGeometricSide,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;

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
    let mut s = DesignParameterScope::empty(
        &scope(ordinal),
        DesignFeatureKind::GeometricRelationship,
        ordinal,
    );
    let mut draft_payload = payload;
    s.try_edit(|draft| {
        draft.byte_offset = 0;
        draft.frame_length = 600;
        draft.reference_count_offset = 9;
        draft.reference_members = ReferenceRun::unlocated(vec![1]);
        draft.paired_byte_offset = 600;
        draft.payload = crate::records::feature::scope::DesignScopePayload::GeometricRelationship(
            draft_payload.take(),
        );
        draft.layout_fixture_references();
        draft.layout_fixture_tail();
    })
    .unwrap();
    s
}

fn occurrence_carrier(rec_idx: u32, guid: &str) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("{STREAM}:design-component-occurrence#{rec_idx}"),
        class_tag: crate::records::references::DesignClassTag::try_from("339".to_owned()).unwrap(),
        record_index: rec_idx,
        byte_offset: u64::from(rec_idx),
        component_record_index: u64::from(rec_idx + 100),
        component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(guid.to_owned())
            .unwrap()
            .into(),
        placement: DesignComponentOccurrencePlacement::Explicit {
            ordinal: std::num::NonZeroU32::new(1).unwrap(),
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        },
        owner_entity: 6,
    })
    .unwrap()
}

struct GeometricModel {
    model: Model,
    carriers: Vec<DesignComponentOccurrence>,
}

impl GeometricModel {
    fn new() -> Self {
        let mut model = Model::new();
        let occ_a_carrier = occurrence_carrier(30, "a0a0a0a0-1111-4222-8333-000000000001");
        let occ_b_carrier = occurrence_carrier(50, "b0b0b0b0-1111-4222-8333-000000000002");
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
            OperandKeys::new(&geom_model.carriers, &[], scopes),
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
    assert_eq!(losses.len(), 1, "{losses:?}");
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
    // Connectors ordered [other (operand 1 -> b), moved (operand 0 -> a/c)].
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
        mk_scope(103, DesignGeometricForm::Angular, 304),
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
            F3dLossCode::AssemblyDesignJointUnprojected.kind(),
            F3dLossCode::AssemblyDesignJointUnprojected.kind(),
        ]
    );
    let FeatureOperation::Joint(cyl_zero) = &features[0].definition.operation else {
        panic!("expected Joint");
    };
    assert_eq!(cyl_zero.kind, JointKind::Concentric);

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
}

/// A cylindrical relationship whose zero offset names a parameter of a joint
/// operand keeps its native kind and its offset, because the name binds. The
/// same offset is a literal zero where no joint names the operand.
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
        DesignParameterScope::empty(&scope(ORIGIN), DesignFeatureKind::JointOrigin, ORIGIN);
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
        let mut stated = crate::design::parameters::read(
            &crate::design::parameters::Inputs {
                parameters: &parameters,
                owners: &owners,
                scopes,
                ordinals: crate::design::features::ordinals(scopes, &timelines),
                ..Default::default()
            },
            &mut Vec::new(),
        )
        .unwrap();
        for parameter in &mut stated {
            if let Value::Number { unit, .. } = &mut parameter.value {
                *unit = Some("mm".to_owned());
            }
        }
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
            vec![F3dLossCode::AssemblyDesignJointUnprojected.kind()]
        )
    );
    assert_eq!(
        kind(&[relationship.clone(), origin]),
        (
            JointKind::Concentric,
            None,
            vec![F3dLossCode::AssemblyGeometricAlignmentNative.kind()]
        )
    );
}

#[test]
fn multi_constraint_and_unread_geometric_relationships_stay_unresolved_with_loss() {
    let geom_model = GeometricModel::new();
    let mut features = [
        geometric_feature("multi", 100),
        geometric_feature("unread", 101),
    ];
    let (p0, pl0) = scalar_parameter(&features[0].id, 301, "m0", 1.0, "cm", Vec::new());
    let (p1, pl1) = scalar_parameter(&features[0].id, 302, "m1", 0.5, "rad", Vec::new());
    let multi = DesignGeometricRelationship {
        operands: [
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
        ],
        constraints: vec![
            DesignGeometricConstraint {
                relation: 300,
                form: DesignGeometricForm::Linear {
                    code: 5,
                    flipped: false,
                },
                owner: 301,
                sides: [side(400, 410, [0.0; 3]), side(500, 510, [0.0; 3])],
            },
            DesignGeometricConstraint {
                relation: 320,
                form: DesignGeometricForm::Angular,
                owner: 302,
                sides: [side(401, 411, [0.0; 3]), side(501, 511, [0.0; 3])],
            },
        ],
    };
    let scopes = [
        relationship_scope(100, Some(multi)),
        relationship_scope(101, None),
    ];
    let losses = run_projection(
        &mut features,
        &definition("root"),
        &scopes,
        &[p0, p1],
        &HashMap::from([pl0, pl1]),
        &geom_model,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        F3dLossCode::AssemblyDesignJointUnprojected.kind()
    );
    assert!(losses[0].message.contains("2 Fusion joint feature(s)"));
    let FeatureOperation::Unresolved {
        family,
        native_options,
        ..
    } = &features[0].definition.operation
    else {
        panic!("expected Unresolved");
    };
    assert_eq!(*family, OperationFamily::Joint);
    assert_eq!(
        native_options.get(&codec_name("constraint_count").unwrap()),
        Some(&NativeOption::Integer(Dimension::Literal(2)))
    );
    assert_eq!(
        native_options.get(&codec_name("constraint.0.offset").unwrap()),
        Some(&NativeOption::Length(Dimension::Parameter(param_id("m0"))))
    );
    assert_eq!(
        native_options.get(&codec_name("constraint.1.angle").unwrap()),
        Some(&NativeOption::Angle(Dimension::Parameter(param_id("m1"))))
    );
    assert!(matches!(
        &features[1].definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Joint,
            ..
        }
    ));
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
            form: DesignGeometricForm::Angular,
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
                    form: DesignGeometricForm::Angular,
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
                        form: DesignGeometricForm::Angular,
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
    assert_eq!(losses.len(), 3, "{losses:?}");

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
        current: vec![CurrentState {
            at: Position::After(last_member),
            bodies: Vec::new(),
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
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

    let report = cadmpeg_ir::validate::validate_neutral(&ir).expect("validation runs");
    assert!(report.is_ok(), "unexpected findings: {report:#?}");
}
