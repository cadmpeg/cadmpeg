// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Loft, PointCondition, SectionForm, Spine};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SectionCondition, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::{FIRST_CONDITION, LAST_CONDITION};
use crate::design_v11::body::tests::{
    group, names, reference, scope, state, Document, Stated, SCOPE, STREAM,
};
use crate::design_v11::parameters::OwnerPlace;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{DesignLoftConstruction, DesignLoftEndCondition};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

const PROFILE: DesignOperandRole = DesignOperandRole::PROFILE;
const POINT: DesignOperandRole = DesignOperandRole::ROLE_0X21;
const RAIL: DesignOperandRole = DesignOperandRole::ROLE_0X7;
const BODIES: DesignOperandRole = DesignOperandRole::BODIES_B;

/// A join whose sections and rails are the groups after `records` and at
/// `rails`.
fn lofted(
    records: &[u32],
    rails: &[u32],
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
) -> Stated {
    guided(records, rails, None, groups)
}

fn guided(
    records: &[u32],
    rails: &[u32],
    centerline: Option<u64>,
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
) -> Stated {
    let sharp = |section: Option<&u32>, groups: &[DesignConstructionOperandGroup]| {
        let is_point = groups.iter().any(|group| {
            section.is_some_and(|section| group.record_index == section + 1)
                && group.role() == POINT
        });
        Some(ended(if is_point { 4 } else { 0 }))
    };
    let groups = groups.into_iter().collect::<Vec<_>>();
    let conditions = [
        sharp(records.first(), &groups),
        sharp(records.last(), &groups),
    ];
    guided_document(records, rails, centerline, conditions, groups).stated()
}

/// Offset of the result operation of a standard prefix in a scope at offset 0.
const STANDARD_OPERATION: u64 = 29;

/// A stored end condition without parameters.
fn ended(value: u32) -> DesignLoftEndCondition {
    DesignLoftEndCondition {
        alignment: 0,
        value,
        offset: 80,
        angle_owner: None,
        weight_owner: None,
    }
}

fn guided_document(
    records: &[u32],
    rails: &[u32],
    centerline: Option<u64>,
    conditions: [Option<DesignLoftEndCondition>; 2],
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
) -> Document {
    let mut scope = scope(DesignFeatureKind::Loft);
    if let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() {
        *slot = Some(DesignLoftConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: STANDARD_OPERATION,
            reference_target: centerline,
            section_records: records.to_vec(),
            rail_groups: rails.to_vec(),
            closed_flag: None,
            solid_flag: None,
            merge_flag: None,
            first_condition: conditions[0],
            last_condition: conditions[1],
        });
    }
    Document::new([scope]).groups(groups)
}

fn loft(stated: &Stated) -> &Loft {
    let FeatureOperation::Loft(loft) = &stated.operation else {
        panic!("expected a loft")
    };
    loft
}

fn sections(stated: &Stated) -> Vec<Vec<i64>> {
    loft(stated)
        .sections
        .iter()
        .map(|section| {
            let SectionForm::Profile(profile) = &section.form else {
                panic!("expected a profile")
            };
            names(profile)
        })
        .collect()
}

#[test]
fn a_loft_states_its_sections_its_rails_and_its_bodies() {
    let stated = lofted(
        &[109, 99],
        &[120, 130],
        [
            group(0, 100, &[101], PROFILE),
            group(2, 110, &[111, 112], PROFILE),
            group(5, 120, &[121], RAIL),
            group(7, 130, &[131], RAIL),
            group(9, 140, &[141], BODIES),
        ],
    );
    assert!(stated.noted(F3dLossCode::FeatureSweepResultModeInferred));
    assert!(stated.complete());
    assert_eq!(sections(&stated), [vec![111, 112], vec![101]]);
    let loft = loft(&stated);
    assert_eq!(
        loft.guides
            .iter()
            .map(|guide| names(&guide.path))
            .collect::<Vec<_>>(),
        [[121], [131]]
    );
    assert!(loft.start.is_none() && loft.end.is_none() && loft.spine.is_none());
    let Some(Boolean::Apply {
        op: BooleanOp::Join,
        targets: Some(Targets::Selected(targets)),
    }) = &loft.output.boolean
    else {
        panic!("expected a join")
    };
    assert_eq!(names(targets), [141]);
}

#[test]
fn point_sections_end_the_loft_and_the_reference_before_its_body_is_its_centerline() {
    let stated = guided(
        &[99, 109, 119],
        &[],
        Some(130),
        [
            group(0, 100, &[101], POINT),
            group(2, 110, &[111], PROFILE),
            group(4, 120, &[121], POINT),
            group(6, 130, &[131], RAIL),
            group(8, 140, &[141], BODIES),
        ],
    );
    assert!(stated.noted(F3dLossCode::FeatureSweepResultModeInferred));
    assert!(stated.complete());
    assert_eq!(sections(&stated), [[111]]);
    let loft = loft(&stated);
    for (end, record) in [(&loft.start, 101), (&loft.end, 121)] {
        let point = &end.as_ref().unwrap().point;
        assert_eq!(names(reference(&point.inputs[0])), [record]);
    }
    let Some(Spine::Centerline { path, .. }) = &loft.spine else {
        panic!("expected a centerline")
    };
    assert_eq!(names(path), [131]);
    assert!(loft.guides.is_empty());
}

#[test]
fn a_sole_rail_list_entry_is_a_rail_and_role_0x7_is_charged() {
    for (role, charged) in [(DesignOperandRole::ROLE_0X5, false), (RAIL, true)] {
        let stated = lofted(
            &[99, 109],
            &[120],
            [
                group(0, 100, &[101], PROFILE),
                group(2, 110, &[111], PROFILE),
                group(5, 120, &[121], role),
                group(7, 140, &[141], BODIES),
            ],
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureLoftRailRoleAssumed),
            charged
        );
        let loft = loft(&stated);
        assert!(loft.spine.is_none());
        let [rail] = loft.guides.as_slice() else {
            panic!("expected one rail")
        };
        assert_eq!(names(&rail.path), [121]);
    }
}

/// The Loft of two profiles whose first section has the parameters
/// `Start Weight` and `Start TakeOff Angle` and whose last section is free.
#[test]
fn a_direction_condition_states_the_angle_and_the_weight_of_its_own_section() {
    let mut document = guided_document(
        &[99, 109],
        &[],
        None,
        [
            Some(DesignLoftEndCondition {
                angle_owner: Some(63),
                weight_owner: Some(60),
                ..ended(3)
            }),
            Some(ended(0)),
        ],
        [
            group(0, 100, &[101], PROFILE),
            group(2, 110, &[111], PROFILE),
            group(7, 140, &[141], BODIES),
        ],
    );
    for (record, role, quantity, value) in [
        (60, "Start Weight", Quantity::REAL, 1.0),
        (
            63,
            "Start TakeOff Angle",
            Quantity::ANGLE,
            std::f64::consts::FRAC_PI_3,
        ),
    ] {
        let value = crate::test_support::real(value);
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            ParameterValue::Number(value),
        );
        let ordinal = document.parameters.len() - 1;
        let native = format!("{STREAM}:design-parameter#{record}");
        document.parameters[ordinal].native_ref =
            cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: (STREAM.to_owned(), SCOPE),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index: record,
                evaluated: value,
            },
        );
    }
    let stated = document.stated();
    assert!(stated.complete());
    let loft = loft(&stated);
    assert_eq!(
        loft.sections[0].condition,
        Some(SectionCondition::NormalToProfile {
            angle: Some(Dimension::Parameter(document.parameters[1].id.clone())),
            weight: Some(Dimension::Parameter(document.parameters[0].id.clone())),
        })
    );
    assert_eq!(
        loft.sections[1].condition,
        Some(SectionCondition::Free { support: None })
    );
}

#[test]
fn an_end_condition_that_is_not_read_is_unstated_and_charged() {
    let stated = |first, last_role, last| {
        guided_document(
            &[99, 109],
            &[],
            None,
            [first, last],
            [
                group(0, 100, &[101], PROFILE),
                group(2, 110, &[111], last_role),
                group(7, 140, &[141], BODIES),
            ],
        )
        .stated()
    };
    for first in [None, Some(ended(4)), Some(ended(6))] {
        let stated = stated(first, PROFILE, Some(ended(0)));
        assert!(stated.marked);
        assert!(stated.lost(FIRST_CONDITION));
        assert!(!stated.lost(LAST_CONDITION));
        let loft = loft(&stated);
        assert_eq!(loft.sections[0].condition, None);
        assert_eq!(
            loft.sections[1].condition,
            Some(SectionCondition::Free { support: None })
        );
    }
    for (value, condition) in [
        (
            1,
            SectionCondition::Tangent {
                support: None,
                weight: None,
                flip: None,
            },
        ),
        (
            2,
            SectionCondition::Curvature {
                support: None,
                weight: None,
                flip: None,
            },
        ),
    ] {
        let stated = stated(Some(ended(value)), PROFILE, Some(ended(0)));
        assert!(stated.lost("the weight of a section"));
        assert_eq!(loft(&stated).sections[0].condition, Some(condition));
    }
    let aligned = DesignLoftEndCondition {
        alignment: 2,
        ..ended(0)
    };
    let aligned = stated(Some(aligned), PROFILE, Some(ended(0)));
    assert!(aligned.lost("the edge alignment of a section (DR-331)"));
    let aligned_point = DesignLoftEndCondition {
        alignment: 2,
        ..ended(4)
    };
    let aligned_point = stated(Some(ended(0)), POINT, Some(aligned_point));
    assert!(aligned_point.lost("the edge alignment of a section (DR-331)"));
    assert_eq!(
        loft(&aligned_point).end.as_ref().unwrap().condition,
        Some(PointCondition::Sharp)
    );
    let unweighted = stated(Some(ended(0)), POINT, Some(ended(5)));
    assert!(unweighted.lost("the weight of a point section"));
    assert_eq!(
        loft(&unweighted).end.as_ref().unwrap().condition,
        Some(PointCondition::Tangent { weight: None })
    );
    let sharp = stated(Some(ended(0)), POINT, Some(ended(4)));
    assert!(sharp.complete());
    assert_eq!(
        loft(&sharp).end.as_ref().unwrap().condition,
        Some(PointCondition::Sharp)
    );
}

#[test]
fn a_loft_states_its_tangent_edge_merge_flag() {
    use crate::layout::{
        compact_loft_operation_prefix as compact, standard_loft_operation_prefix as standard,
    };
    use crate::records::feature::path_features::DesignStoredFlag;
    for (operation, merge) in [
        (compact::OPERATION, compact::MERGE_TANGENT_EDGES),
        (standard::OPERATION, standard::MERGE_TANGENT_EDGES),
    ] {
        for (value, expected) in [(0, Some(false)), (1, Some(true)), (7, None)] {
            let mut document = guided_document(
                &[99, 109],
                &[],
                None,
                [Some(ended(0)); 2],
                [
                    group(0, 100, &[101], PROFILE),
                    group(2, 110, &[111], PROFILE),
                    group(7, 140, &[141], BODIES),
                ],
            );
            let scope = &mut document.records.design_parameter_scopes[0];
            let start = scope.byte_offset();
            let at = |offset: usize| start + u64::try_from(offset).unwrap();
            let DesignScopePayloadMut::Loft(Some(stored)) = scope.payload_mut() else {
                panic!("a loft scope")
            };
            stored.operation_offset = at(operation);
            stored.merge_flag = Some(DesignStoredFlag {
                value,
                offset: at(merge),
            });
            let stated = document.stated();
            assert_eq!(stated.complete(), expected.is_some());
            assert_eq!(
                stated.lost("the tangent-edge merge setting (DR-331)"),
                expected.is_none()
            );
            assert_eq!(
                loft(&stated).shape.merge_tangent_faces,
                expected.map(Dimension::Literal)
            );
        }
    }
}

#[test]
fn a_three_flag_loft_leaves_its_merge_setting_unstated_and_charged() {
    for operation in [
        crate::layout::three_flag_compact_loft_operation_prefix::OPERATION,
        crate::layout::three_flag_standard_loft_operation_prefix::OPERATION,
    ] {
        let mut document = guided_document(
            &[99, 109],
            &[],
            None,
            [Some(ended(0)); 2],
            [
                group(0, 100, &[101], PROFILE),
                group(2, 110, &[111], PROFILE),
                group(7, 140, &[141], BODIES),
            ],
        );
        let scope = &mut document.records.design_parameter_scopes[0];
        let start = scope.byte_offset();
        let DesignScopePayloadMut::Loft(Some(stored)) = scope.payload_mut() else {
            panic!("a loft scope")
        };
        stored.operation_offset = start + u64::try_from(operation).unwrap();
        let stated = document.stated();
        assert!(stated.lost("the tangent-edge merge setting (DR-331)"));
        assert_eq!(loft(&stated).shape.merge_tangent_faces, None);
    }
}

#[test]
fn an_operand_of_a_loft_that_is_not_read_is_named() {
    let stated = lofted(
        &[99, 109],
        &[120],
        [
            group(0, 100, &[], PROFILE),
            group(2, 110, &[111], PROFILE),
            group(5, 120, &[121], RAIL),
            group(7, 140, &[141], BODIES),
        ],
    );
    assert!(!stated.marked);
    assert!(stated.lost("a section"));

    let stated = lofted(
        &[99, 109, 119],
        &[],
        [
            group(0, 100, &[101], PROFILE),
            group(2, 110, &[111], POINT),
            group(5, 120, &[121], PROFILE),
            group(7, 140, &[141], BODIES),
        ],
    );
    assert!(stated.marked);
    assert!(stated.lost("a point between two sections"));
    assert_eq!(sections(&stated), [[101], [121]]);
}

/// The first feature of a design joins its bodies with an empty state.
#[test]
fn a_join_with_an_empty_state_makes_a_new_body_and_misses_no_target() {
    let conditions = [Some(ended(0)), Some(ended(0))];
    let sections = [
        group(0, 100, &[101], PROFILE),
        group(2, 110, &[111], PROFILE),
    ];
    let mut document = guided_document(&[109, 99], &[], None, conditions, sections);
    assert!(document.stated().lost("the target bodies"));
    document.records.design_parameter_scopes[0].input_states = vec![state(4, Vec::new())];
    let stated = document.stated();
    assert!(stated.complete());
    assert_eq!(loft(&stated).output.boolean, Some(Boolean::NewBody));
}

#[test]
fn a_new_body_with_a_body_group_names_the_group() {
    let sections = [
        group(0, 100, &[101], PROFILE),
        group(2, 110, &[111], PROFILE),
        group(9, 140, &[141], BODIES),
    ];
    let conditions = [Some(ended(0)), Some(ended(0))];
    let mut document = guided_document(&[109, 99], &[], None, conditions, sections);
    if let DesignScopePayloadMut::Loft(Some(stored)) =
        document.records.design_parameter_scopes[0].payload_mut()
    {
        stored.operation = DesignExtrudeOperation::NewBody;
    }
    assert!(document.stated().lost("the bodies of a new body"));
}

#[test]
fn a_loft_states_closed_and_its_body_form_from_its_stored_flags() {
    use crate::records::feature::path_features::DesignStoredFlag;
    use cadmpeg_ir::design::options::BodyForm;
    for (closed, solid, expected_closed, expected_body, inferred) in [
        (Some(1), Some(1), Some(true), Some(BodyForm::Solid), false),
        (Some(0), Some(1), Some(false), Some(BodyForm::Solid), false),
        (Some(2), Some(1), None, Some(BodyForm::Solid), false),
        (None, None, None, Some(BodyForm::Solid), true),
    ] {
        let mut scope = scope(DesignFeatureKind::Loft);
        if let DesignScopePayloadMut::Loft(slot) = scope.payload_mut() {
            *slot = Some(DesignLoftConstruction {
                operation: DesignExtrudeOperation::Join,
                operation_offset: 29,
                reference_target: None,
                section_records: vec![99, 109],
                rail_groups: Vec::new(),
                closed_flag: closed.map(|value| DesignStoredFlag { value, offset: 56 }),
                solid_flag: solid.map(|value| DesignStoredFlag { value, offset: 57 }),
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            });
        }
        let stated = Document::new([scope])
            .groups([
                group(0, 100, &[101], PROFILE),
                group(2, 110, &[111], PROFILE),
                group(9, 140, &[141], BODIES),
            ])
            .stated();
        let loft = loft(&stated);
        assert_eq!(
            loft.shape.closed,
            expected_closed.map(cadmpeg_ir::design::dimension::Dimension::Literal),
            "{closed:?}"
        );
        assert_eq!(loft.output.body, expected_body, "{solid:?}");
        assert_eq!(
            stated.noted(F3dLossCode::FeatureSweepResultModeInferred),
            inferred,
            "{solid:?}"
        );
        assert_eq!(
            stated.lost("the closed setting"),
            closed == Some(2),
            "{closed:?}"
        );
    }
}

#[test]
fn square_to_terminal_point_resolves_in_both_section_orders() {
    use std::collections::BTreeMap;

    use cadmpeg_ir::design::construction::{Construction, FrameValue};
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::{
        FeatureId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
    };
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchPlane, SketchSolve, Spatial,
        SpatialCurve,
    };
    use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picks, SketchRegion};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    use crate::records::feature::swept_selection::{
        DesignGroupProfile, DesignSelectedProfile, DesignSelectedRegions,
    };
    use crate::records::feature::work_geometry::{
        DesignWorkPointConstruction, DesignWorkPointRule, DesignWorkPointRuleForm,
    };
    use crate::records::sketch_geometry::{
        SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft,
        SketchPointRecordForm,
    };
    use crate::records::topology::entity_selection::{
        DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft, SelectionSerializationForm,
    };

    let owner = FeatureId::mint("f3d:model:feature#sketch").unwrap();
    let sketch_id = SketchId::mint("f3d:model:sketch#1").unwrap();
    let corner_ids: Vec<SketchEntityId> = (1..=4)
        .map(|i| SketchEntityId::mint(format!("f3d:model:sketch-entity#{i}")).unwrap())
        .collect();
    let tip_2d_id = SketchEntityId::mint("f3d:model:sketch-entity#5").unwrap();
    let tip_2d_native = format!(
        "{}:sketch-point#201",
        crate::design_v11::body::tests::STREAM
    );
    let square_entities: Vec<SketchEntity<Planar>> = [
        (0.0, 0.0, 10.0, 0.0),
        (10.0, 0.0, 10.0, 10.0),
        (10.0, 10.0, 0.0, 10.0),
        (0.0, 10.0, 0.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    .map(|(idx, (u0, v0, u1, v1))| SketchEntity {
        id: corner_ids[idx].clone(),
        sketch: sketch_id.clone(),
        definition: EntityDefinition::Free(PlanarCurve::Line {
            start: cadmpeg_ir::units::FinitePoint2::new(Point2::new(u0, v0)).unwrap(),
            end: cadmpeg_ir::units::FinitePoint2::new(Point2::new(u1, v1)).unwrap(),
        }),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    })
    .collect();
    let tip_2d_entity = SketchEntity {
        id: tip_2d_id,
        sketch: sketch_id.clone(),
        definition: EntityDefinition::Free(PlanarCurve::Point(
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(5.0, 5.0)).unwrap(),
        )),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: cadmpeg_ir::native::native_record_id(tip_2d_native.clone()),
    };
    let square_uses: Vec<BoundaryUse> = corner_ids.into_iter().map(BoundaryUse::whole).collect();
    let region = SketchRegion {
        outer: square_uses,
        holes: Vec::new(),
    };

    let plane_frame = FrameValue {
        origin: FinitePoint3::new(Point3::new(1.0, 2.0, 10.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let mut all_planar_entities = square_entities;
    all_planar_entities.push(tip_2d_entity);

    let sketch_record = cadmpeg_ir::design::ops::sketch::Sketch {
        id: sketch_id.clone(),
        owner: owner.clone(),
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(plane_frame),
            resolved_in: BTreeMap::default(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    };

    let spatial_sketch_id = SpatialSketchId::mint("f3d:model:spatial-sketch#1").unwrap();
    let spatial_point_id =
        SpatialSketchEntityId::mint("f3d:model:spatial-sketch-entity#1").unwrap();
    let spatial_point_native = format!(
        "{}:sketch-point#202",
        crate::design_v11::body::tests::STREAM
    );
    let spatial_point_pos = FinitePoint3::new(Point3::new(3.0, 4.0, 15.0)).unwrap();
    let spatial_point_entity = SketchEntity::<Spatial> {
        id: spatial_point_id,
        sketch: spatial_sketch_id.clone(),
        definition: EntityDefinition::Free(SpatialCurve::Point(spatial_point_pos)),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: cadmpeg_ir::native::native_record_id(spatial_point_native.clone()),
    };

    let work_point_pos = FinitePoint3::new(Point3::new(7.0, 8.0, 20.0)).unwrap();
    let mut work_point_scope =
        crate::design_v11::body::tests::scope_at(DesignFeatureKind::WorkPoint, 50);
    if let DesignScopePayloadMut::WorkPoint(slot) = work_point_scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 51,
            point_record_byte_offset: 0,
            position: [
                FiniteReal::new(0.7).unwrap(),
                FiniteReal::new(0.8).unwrap(),
                FiniteReal::new(2.0).unwrap(),
            ],
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Native {
                reference_type: 0,
                inputs: Vec::new(),
            })
            .unwrap(),
            reference_type_offset: 0,
        });
    }

    let make_point_operand = |record: u32, primary: u64, secondary: Option<u64>| {
        DesignEntitySelectionOperand::try_new(DesignEntitySelectionOperandDraft {
            id: format!(
                "{}:entity-selection#{record}",
                crate::design_v11::body::tests::STREAM
            ),
            scope_record_index: crate::design_v11::body::tests::SCOPE,
            group_record_index: 110,
            group_member_ordinal: 0,
            record_index: record,
            byte_offset: 0,
            class_tag: "372".to_owned().try_into().unwrap(),
            asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 10,
            context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 50,
            serialization_form: SelectionSerializationForm::Zero,
            identity_record_index: record + 3,
            identity_record_offset: 100,
            primary_identity: primary,
            primary_identity_offset: 121,
            secondary: secondary.map(|id| crate::records::identity::DesignSecondaryIdentity {
                identity: crate::records::identity::Located {
                    value: id,
                    offset: 129,
                },
                curve_identity: None,
            }),
            historical_edge_candidates: Vec::new(),
            historical_face_candidates: Vec::new(),
            resolved_edge_slot: None,
            next_record_index: record + 4,
            next_byte_offset: if secondary.is_some() { 137 } else { 129 },
        })
        .unwrap()
    };

    let sketch_point_record = SketchPoint::try_from(SketchPointDraft {
        id: tip_2d_native,
        record_index: 201,
        owner_reference: Some(172),
        geometry_group: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        byte_offset: 100,
        coordinate_offset: 120,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            5,
            SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(5.0, 5.0),
    })
    .unwrap();

    // Order 1: [square, sketch-point], Order 2: [sketch-point, square]
    for (order, expect_start) in [(&[99, 109][..], false), (&[109, 99][..], true)] {
        let mut loft_scope = scope(DesignFeatureKind::Loft);
        if let DesignScopePayloadMut::Loft(slot) = loft_scope.payload_mut() {
            *slot = Some(DesignLoftConstruction {
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: STANDARD_OPERATION,
                reference_target: None,
                section_records: order.to_vec(),
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            });
        }
        loft_scope.group_profiles.push(DesignGroupProfile {
            group_record_index: 100,
            selected: DesignSelectedProfile::Regions(DesignSelectedRegions {
                sketch: sketch_id.clone(),
                regions: vec![region.clone()],
            }),
        });
        let mut doc = Document::new([loft_scope, work_point_scope.clone()])
            .groups([group(0, 100, &[101], PROFILE), group(1, 110, &[111], POINT)])
            .entities([make_point_operand(111, 172, Some(5))]);
        doc.records.sketch_points.push(sketch_point_record.clone());
        doc.ir.design.sketches = vec![sketch_record.clone()];
        doc.ir.design.sketch_entities = all_planar_entities.clone();
        doc.ir.design.spatial_sketches = vec![cadmpeg_ir::design::ops::sketch::SpatialSketch {
            id: spatial_sketch_id.clone(),
            owner: owner.clone(),
            name: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        }];
        doc.ir.design.spatial_sketch_entities = vec![spatial_point_entity.clone()];
        doc.sketches.records.push(sketch_record.clone());
        doc.sketches.entities = all_planar_entities.clone();
        doc.sketches.spatial = doc.ir.design.spatial_sketches.clone();
        doc.sketches.spatial_entities = doc.ir.design.spatial_sketch_entities.clone();

        let stated = doc.stated();
        let loft = loft(&stated);
        assert_eq!(loft.sections.len(), 1);
        let SectionForm::Profile(profile) = &loft.sections[0].form else {
            panic!("expected profile section");
        };
        let Picks::Named(picks) = &profile.picks else {
            panic!("expected named profile picks");
        };
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::SketchRegion {
                sketch: sketch_id.clone(),
                region: region.clone(),
            }
        );
        let expected_point = FinitePoint3::new(Point3::new(6.0, 7.0, 10.0)).unwrap();
        if expect_start {
            assert_eq!(
                loft.start.as_ref().and_then(|s| s.point.resolved),
                Some(expected_point)
            );
            assert!(loft.end.is_none());
        } else {
            assert!(loft.start.is_none());
            assert_eq!(
                loft.end.as_ref().and_then(|s| s.point.resolved),
                Some(expected_point)
            );
        }
    }

    // Spatial sketch point & WorkPoint also resolve to world 3D coordinates.
    for (operand, expected) in [
        (make_point_operand(111, 173, Some(1)), spatial_point_pos),
        (make_point_operand(111, 49, None), work_point_pos),
    ] {
        let mut loft_scope = scope(DesignFeatureKind::Loft);
        if let DesignScopePayloadMut::Loft(slot) = loft_scope.payload_mut() {
            *slot = Some(DesignLoftConstruction {
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: STANDARD_OPERATION,
                reference_target: None,
                section_records: vec![99, 109],
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            });
        }
        loft_scope.group_profiles.push(DesignGroupProfile {
            group_record_index: 100,
            selected: DesignSelectedProfile::Regions(DesignSelectedRegions {
                sketch: sketch_id.clone(),
                regions: vec![region.clone()],
            }),
        });
        let mut doc = Document::new([loft_scope, work_point_scope.clone()])
            .groups([group(0, 100, &[101], PROFILE), group(1, 110, &[111], POINT)])
            .entities([operand]);
        doc.records.sketch_points.push(
            SketchPoint::try_from(SketchPointDraft {
                id: spatial_point_native.clone(),
                record_index: 202,
                owner_reference: Some(173),
                geometry_group: None,
                class_tag: "300".to_owned().try_into().unwrap(),
                byte_offset: 120,
                coordinate_offset: 140,
                companion: SketchPointCompanion {
                    incident_curves: Vec::new(),
                },
                record_form: SketchPointRecordForm::version11(
                    1,
                    SketchPointClosure::Selector0State0,
                    None,
                    0.0,
                ),
                paired_reference: 0,
                coordinates: Point2::new(3.0, 4.0),
            })
            .unwrap(),
        );
        doc.ir.design.sketches = vec![sketch_record.clone()];
        doc.ir.design.sketch_entities = all_planar_entities.clone();
        doc.ir.design.spatial_sketches = vec![cadmpeg_ir::design::ops::sketch::SpatialSketch {
            id: spatial_sketch_id.clone(),
            owner: owner.clone(),
            name: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        }];
        doc.ir.design.spatial_sketch_entities = vec![spatial_point_entity.clone()];
        doc.sketches.records.push(sketch_record.clone());
        doc.sketches.entities = all_planar_entities.clone();
        doc.sketches.spatial = doc.ir.design.spatial_sketches.clone();
        doc.sketches.spatial_entities = doc.ir.design.spatial_sketch_entities.clone();

        let stated = doc.stated();
        let loft = loft(&stated);
        assert_eq!(
            loft.end.as_ref().and_then(|s| s.point.resolved),
            Some(expected)
        );
    }
}

#[test]
fn one_selected_region_of_a_two_region_sketch_selects_only_that_region() {
    use std::collections::BTreeMap;

    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchPlane, SketchSolve,
    };
    use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picks, SketchRegion};
    use cadmpeg_ir::math::Point2;

    use crate::records::feature::swept_selection::{
        DesignGroupProfile, DesignSelectedProfile, DesignSelectedRegions,
    };

    let owner = FeatureId::mint("f3d:model:feature#sketch").unwrap();
    let sketch_id = SketchId::mint("f3d:model:sketch#two-regions").unwrap();
    let entity = |i: u32, p0: (f64, f64), p1: (f64, f64)| {
        let id = SketchEntityId::mint(format!("f3d:model:sketch-entity#{i}")).unwrap();
        let rec = SketchEntity::<Planar> {
            id: id.clone(),
            sketch: sketch_id.clone(),
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: cadmpeg_ir::units::FinitePoint2::new(Point2::new(p0.0, p0.1)).unwrap(),
                end: cadmpeg_ir::units::FinitePoint2::new(Point2::new(p1.0, p1.1)).unwrap(),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: None,
        };
        (id, rec)
    };
    let (e1, r1) = entity(1, (0.0, 0.0), (10.0, 0.0));
    let (e2, r2) = entity(2, (10.0, 0.0), (10.0, 10.0));
    let (e3, r3) = entity(3, (10.0, 10.0), (0.0, 10.0));
    let (e4, r4) = entity(4, (0.0, 10.0), (0.0, 0.0));
    let (e5, r5) = entity(5, (20.0, 0.0), (25.0, 0.0));
    let (e6, r6) = entity(6, (25.0, 0.0), (25.0, 5.0));
    let (e7, r7) = entity(7, (25.0, 5.0), (20.0, 5.0));
    let (e8, r8) = entity(8, (20.0, 5.0), (20.0, 0.0));

    let make_region = |ids: [SketchEntityId; 4]| SketchRegion {
        outer: ids.into_iter().map(BoundaryUse::whole).collect(),
        holes: Vec::new(),
    };
    let region_a = make_region([e1, e2, e3, e4]);
    let region_b = make_region([e5, e6, e7, e8]);

    let sketch = cadmpeg_ir::design::ops::sketch::Sketch {
        id: sketch_id.clone(),
        owner,
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    };

    let build_and_decode = |group_recs: [u32; 2], member_recs: [u32; 2]| {
        let mut loft_scope = scope(DesignFeatureKind::Loft);
        if let DesignScopePayloadMut::Loft(slot) = loft_scope.payload_mut() {
            *slot = Some(DesignLoftConstruction {
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: STANDARD_OPERATION,
                reference_target: None,
                section_records: vec![group_recs[0] - 1, group_recs[1] - 1],
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            });
        }
        loft_scope.group_profiles.extend([
            DesignGroupProfile {
                group_record_index: group_recs[0],
                selected: DesignSelectedProfile::Regions(DesignSelectedRegions {
                    sketch: sketch_id.clone(),
                    regions: vec![region_a.clone()],
                }),
            },
            DesignGroupProfile {
                group_record_index: group_recs[1],
                selected: DesignSelectedProfile::Regions(DesignSelectedRegions {
                    sketch: sketch_id.clone(),
                    regions: vec![region_b.clone()],
                }),
            },
        ]);
        let mut doc = Document::new([loft_scope]).groups([
            group(0, group_recs[0], &[member_recs[0]], PROFILE),
            group(2, group_recs[1], &[member_recs[1]], PROFILE),
        ]);
        let entities = vec![
            r1.clone(),
            r2.clone(),
            r3.clone(),
            r4.clone(),
            r5.clone(),
            r6.clone(),
            r7.clone(),
            r8.clone(),
        ];
        doc.ir.design.sketches = vec![sketch.clone()];
        doc.ir.design.sketch_entities = entities.clone();
        doc.sketches.records.push(sketch.clone());
        doc.sketches.entities = entities;
        loft(&doc.stated()).clone()
    };

    let first = build_and_decode([100, 110], [101, 111]);
    let renamed = build_and_decode([500, 600], [505, 606]);
    for (idx, expected_region) in [&region_a, &region_b].into_iter().enumerate() {
        let SectionForm::Profile(profile) = &first.sections[idx].form else {
            panic!("expected profile section");
        };
        let Picks::Named(picks) = &profile.picks else {
            panic!("expected named picks");
        };
        assert_eq!(picks.as_slice().len(), 1);
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::SketchRegion {
                sketch: sketch_id.clone(),
                region: expected_region.clone(),
            }
        );
    }

    let strip_native = |mut op: Loft| {
        for section in &mut op.sections {
            let SectionForm::Profile(selection) = &mut section.form else {
                continue;
            };
            if let Picks::Named(members) = &mut selection.picks {
                let mut picks = members.as_slice().to_vec();
                for pick in &mut picks {
                    pick.native = None;
                }
                *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
            }
        }
        op
    };
    assert_eq!(strip_native(first), strip_native(renamed));
}
