// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};

fn bind(slots: Vec<i64>) -> (Picked, Vec<LossNote>) {
    bind_faces(slots, false)
}

fn bind_faces(slots: Vec<i64>, candidates: bool) -> (Picked, Vec<LossNote>) {
    bind_faces_in_states(slots, candidates, false)
}

fn bind_faces_in_states(
    slots: Vec<i64>,
    candidates: bool,
    extra_state: bool,
) -> (Picked, Vec<LossNote>) {
    bind_input_in_states(slots, candidates, extra_state, None)
}

fn bind_input_in_states(
    slots: Vec<i64>,
    candidates: bool,
    extra_state: bool,
    checked: Option<DesignDatumEntity>,
) -> (Picked, Vec<LossNote>) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let mut scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
    scope.datum_inputs = checked
        .into_iter()
        .map(|entity| DesignDatumInput {
            record_index: 101,
            entity: Some(entity),
            point_native_id: None,
            sketch_scope_record_index: None,
            position: None,
        })
        .collect();
    let operation = json::from_value(cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": "plane", "value": {
                "inputs": [{"reference": {"kind": "picks", "value": {
                    "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                    }]}
                }}}], "after": [], "resolved_in": {}
            }}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let topology = Topology {
        faces: vec![
            bare_face("f3d:brep:entity#7"),
            bare_face("f3d:brep:entity#8"),
        ],
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    if extra_state {
        let mut evaluation = ir.design.evaluations[0].clone();
        evaluation.id = EvaluationId::mint("f3d:eval:evaluation#alternate").unwrap();
        evaluation
            .content
            .as_mut()
            .unwrap()
            .delta
            .records
            .faces
            .push(bare_face("f3d:brep:entity#99"));
        ir.design.evaluations.push(evaluation);
    }
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut operand = face_operand(
        101,
        0,
        if candidates {
            Vec::new()
        } else {
            slots.clone()
        },
    );
    if candidates {
        operand.recipe_program = vec![0, -1];
        operand.candidate_faces = slots
            .into_iter()
            .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .collect();
    }
    records.design_face_operands.push(operand);
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Datum(datum) = &ir.design.features[1].definition.operation else {
        panic!("expected datum")
    };
    let DatumElement::Plane(plane) = &datum.element else {
        panic!("expected plane")
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    (members.as_slice()[0].clone(), losses)
}

#[track_caller]
fn assert_binds(pick: &Picked, losses: &[LossNote], entity: EntityRef, code: F3dLossCode) {
    assert_eq!(pick.resolved, Some(vec![entity]));
    assert!(losses.iter().any(|loss| loss.code == code.kind()));
}

#[track_caller]
fn assert_element_unresolved(pick: &Picked, losses: &[LossNote]) {
    assert!(pick.resolved.is_none());
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureDatumElementUnresolved.kind()));
}

#[track_caller]
fn assert_multiple_unresolved(pick: &Picked, losses: &[LossNote]) {
    assert!(pick.resolved.is_none());
    assert!(losses.iter().any(|loss| loss.code
        == F3dLossCode::FeatureDatumElementUnresolved.kind()
        && loss.message.contains("multiple")));
}

#[test]
fn datum_recipe_binds_one_face_of_the_entering_state_with_an_assumption() {
    let (pick, losses) = bind(vec![7]);
    assert_binds(
        &pick,
        &losses,
        EntityRef::Face(FaceId::mint("f3d:brep:entity#7").unwrap()),
        F3dLossCode::FeatureDatumRecipeAssumed,
    );
}

#[test]
fn datum_record_with_one_face_and_one_edge_stays_ambiguous() {
    let records = Records::default();
    let mut slots =
        super::super::OperandSlots::new(&records, &ScopeHistories::default(), &mut Vec::new());
    let key = (STREAM, SCOPE, 101);
    slots.faces.insert(key, Some((vec![7], false)));
    slots.edges.insert(key, Some((vec![8], false)));
    assert!(slots.resolve_datum(key).is_none());
}

#[test]
fn datum_referenced_candidate_binds_only_in_the_entering_state() {
    let (pick, losses) = bind_faces(vec![7], true);
    assert_binds(
        &pick,
        &losses,
        EntityRef::Face(FaceId::mint("f3d:brep:entity#7").unwrap()),
        F3dLossCode::FeatureDatumReferencedFaceAssumed,
    );
    let (missing, _) = bind_faces(vec![99], true);
    assert!(missing.resolved.is_none());
}

fn checked_face(slot: i64, ranked: bool) -> DesignDatumEntity {
    DesignDatumEntity {
        state_id: 4,
        kind: DesignDatumEntityKind::Face,
        slot,
        brep_source: None,
        ranked,
    }
}

#[test]
fn a_datum_input_that_agrees_with_the_stored_geometry_binds_an_unresolved_recipe() {
    for ranked in [false, true] {
        let (pick, losses) =
            bind_input_in_states(Vec::new(), false, false, Some(checked_face(7, ranked)));
        assert_binds(
            &pick,
            &losses,
            EntityRef::Face(FaceId::mint("f3d:brep:entity#7").unwrap()),
            F3dLossCode::FeatureDatumRecipeAssumed,
        );
        assert!(losses.iter().any(|loss| {
            loss.message.contains("agrees with the stored geometry") != ranked
                && loss.message.contains("several entities") == ranked
        }));
    }
    let (missing, losses) =
        bind_input_in_states(Vec::new(), false, false, Some(checked_face(9, false)));
    assert_element_unresolved(&missing, &losses);
}

#[test]
fn a_sole_agreeing_entity_stands_before_the_recipe_slot_and_a_ranked_one_after_it() {
    for (ranked, slot) in [(false, 7), (true, 8)] {
        let (pick, _) = bind_input_in_states(vec![8], false, false, Some(checked_face(7, ranked)));
        assert_eq!(
            pick.resolved,
            Some(vec![EntityRef::Face(
                FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
            )])
        );
    }
}

#[test]
fn several_referenced_datum_candidates_stay_native() {
    let (pick, losses) = bind_faces(vec![7, 8], true);
    assert_multiple_unresolved(&pick, &losses);
}

#[test]
fn a_candidate_present_in_only_one_entering_state_does_not_disambiguate_another() {
    let (pick, _) = bind_faces_in_states(vec![7, 99], true, true);
    assert!(pick.resolved.is_none());
}

fn synthetic_vertex_recipe(
    record_index: u32,
    resolution: Option<cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexResolution>,
) -> cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipe {
    cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipe::try_new(
        cadmpeg_f3d_native::records::feature::work_geometry::DesignVertexRecipeDraft {
            record_index,
            byte_offset: 100 + u64::from(record_index) * 100,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "306".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 120 + u64::from(record_index) * 100,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            recipe_record_index: record_index + 3,
            recipe_record_byte_offset: 140 + u64::from(record_index) * 100,
            recipe_id: format!("{STREAM}:construction-recipe#{record_index}"),
            recipe_prefix_offset: 151 + u64::from(record_index) * 100,
            recipe_prefix_bytes: Vec::new(),
            recipe_references: Vec::new(),
            recipe_program_offset: 160 + u64::from(record_index) * 100,
            recipe_program: vec![0, -1],
            resolution,
            next_record_index: record_index + 5,
            next_byte_offset: 180 + u64::from(record_index) * 100,
        },
    )
    .unwrap()
}

fn bind_datum_vertex(
    is_work_point: bool,
    vertex_slot: Option<i64>,
    state_vertices: &[i64],
) -> (Picked, Vec<LossNote>) {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    use cadmpeg_f3d_native::records::feature::work_geometry::{
        DesignVertexResolution, DesignWorkPlaneConstruction, DesignWorkPointConstruction,
        DesignWorkPointInput, DesignWorkPointInputCarrier, DesignWorkPointRule,
        DesignWorkPointRuleForm,
    };

    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let mut scope = scope_at(
        if is_work_point {
            DesignFeatureKind::WorkPoint
        } else {
            DesignFeatureKind::WorkPlane
        },
        SCOPE,
    );
    let resolution = vertex_slot.and_then(|slot| DesignVertexResolution::new(4, slot));
    let operation = if is_work_point {
        let input = DesignWorkPointInput::try_new(
            101,
            0,
            Some(Box::new(DesignWorkPointInputCarrier::VertexRecipe {
                recipe: synthetic_vertex_recipe(101, resolution),
            })),
        )
        .unwrap();
        if let DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
            *slot = Some(DesignWorkPointConstruction {
                point_record_index: 100,
                point_record_byte_offset: 0,
                position: crate::test_support::reals([1.0, 2.0, 3.0]),
                position_offset: 0,
                rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input })
                    .unwrap(),
                reference_type_offset: 0,
            });
        }
        json::from_value(cadmpeg_core::json!({
            "kind": "datum", "value": {
                "element": {"kind": "points", "value": [{
                    "inputs": [{"reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                            "target": {"kind": "native", "value": {}},
                            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                        }]}
                    }}}], "after": [], "resolved_in": {}
                }]}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap()
    } else {
        let r0 = synthetic_vertex_recipe(101, resolution);
        let r1 = synthetic_vertex_recipe(
            106,
            vertex_slot.and_then(|slot| DesignVertexResolution::new(4, slot + 1)),
        );
        let r2 = synthetic_vertex_recipe(
            111,
            vertex_slot.and_then(|slot| DesignVertexResolution::new(4, slot + 2)),
        );
        if let DesignScopePayloadMut::WorkPlane(frame) = scope.payload_mut() {
            *frame = Some(
                cadmpeg_f3d_native::records::feature::scope::DesignWorkPlaneTransform {
                    work_plane_transform: [
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ]
                    .try_into()
                    .unwrap(),
                    work_plane_transform_offset: 0,
                    reference: None,
                    work_plane_construction: Some(
                        DesignWorkPlaneConstruction::try_new(100, Box::new([r0, r1, r2])).unwrap(),
                    ),
                    input_selections: None,
                    work_plane_entity: None,
                    work_plane_component_transform: None,
                },
            );
        }
        json::from_value(cadmpeg_core::json!({
            "kind": "datum", "value": {
                "element": {"kind": "plane", "value": {
                    "inputs": [{"reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                            "target": {"kind": "native", "value": {}},
                            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                        }]}
                    }}}], "after": [], "resolved_in": {}
                }}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap()
    };
    let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let topology = Topology {
        vertices: state_vertices
            .iter()
            .map(|slot| {
                cadmpeg_ir::topology::Vertex::new(
                    cadmpeg_ir::ids::VertexId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
                    cadmpeg_ir::ids::PointId::mint(format!("f3d:brep:point#{slot}")).unwrap(),
                )
            })
            .collect(),
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Datum(datum) = &ir.design.features[1].definition.operation else {
        panic!("expected datum")
    };
    let inputs = match &datum.element {
        DatumElement::Plane(plane) => &plane.inputs,
        DatumElement::Points(points) => &points[0].inputs,
        _ => panic!("expected plane or points"),
    };
    let Some(InputReference::Picks(selection)) = &inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks")
    };
    (members.as_slice()[0].clone(), losses)
}

#[test]
fn work_plane_three_point_vertex_resolutions_bind_in_entering_state() {
    let (pick, losses) = bind_datum_vertex(false, Some(43), &[43, 44, 45]);
    assert_binds(
        &pick,
        &losses,
        EntityRef::Vertex(cadmpeg_ir::ids::VertexId::mint("f3d:brep:entity#43").unwrap()),
        F3dLossCode::FeatureDatumRecipeAssumed,
    );

    let (missing, missing_losses) = bind_datum_vertex(false, Some(43), &[99]);
    assert_element_unresolved(&missing, &missing_losses);
}

#[test]
fn work_point_vertex_recipe_resolution_binds_in_element_value_index() {
    let (pick, losses) = bind_datum_vertex(true, Some(43), &[43]);
    assert_binds(
        &pick,
        &losses,
        EntityRef::Vertex(cadmpeg_ir::ids::VertexId::mint("f3d:brep:entity#43").unwrap()),
        F3dLossCode::FeatureDatumRecipeAssumed,
    );

    let (unresolved, unresolved_losses) = bind_datum_vertex(true, None, &[43]);
    assert_element_unresolved(&unresolved, &unresolved_losses);
}

#[test]
fn offset_plane_parent_verifies_oriented_planar_face_and_clears_inferred_loss() {
    use cadmpeg_ir::geometry::{
        analytic::PlaneSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    let surface = |id: &str, origin: Point3, normal: Vector3, u_axis: Vector3| {
        Surface::new(
            SurfaceId::mint(id).unwrap(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(origin, normal, u_axis).unwrap(),
            )),
        )
    };
    let face = |id: &str, surf: &str, sense: Sense| {
        Face::new(
            FaceId::mint(id).unwrap(),
            ShellId::mint("f3d:brep:shell#1").unwrap(),
            SurfaceId::mint(surf).unwrap(),
            sense,
            FaceLoops::Unspecified { loops: Vec::new() },
        )
    };
    let run_case = |surf_origin: Point3,
                    surf_normal: Vector3,
                    sense: Sense,
                    planar: bool|
     -> (Picked, Vec<LossNote>, Vec<Mark>) {
        let base = feature(
            "f3d:model:feature#base",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
        let operation = json::from_value(cadmpeg_core::json!({
            "kind": "datum", "value": {
                "element": {"kind": "plane", "value": {
                    "inputs": [{
                        "role": {"subject": "whole", "relation": {"kind": "offset"}},
                        "value": {"kind": "length", "value": {"kind": "parameter", "value": "f3d:model:parameter#d1"}},
                        "reference": {"kind": "picks", "value": {
                            "at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                                "target": {"kind": "native", "value": {}},
                                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}},
                                "witness": {
                                    "curves": [],
                                    "surface": {
                                        "kind": "plane",
                                        "origin": {"x": 0.0, "y": 0.0, "z": 5.0},
                                        "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                                        "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                                    }
                                }
                            }]}
                        }}
                    }],
                    "after": [],
                    "resolved": {
                        "origin": {"x": 0.0, "y": 0.0, "z": 15.0},
                        "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                        "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0}
                    },
                    "resolved_in": {}
                }}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap();
        let datum = feature("f3d:model:feature#datum", Some(&scope.id), operation);
        let datum_id = datum.id.clone();
        let base_id = base.id.clone();
        let surf_rec = if planar {
            surface(
                "f3d:brep:surface#1",
                surf_origin,
                surf_normal,
                Vector3::new(1.0, 0.0, 0.0),
            )
        } else {
            Surface::new(
                SurfaceId::mint("f3d:brep:surface#1").unwrap(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            )
        };
        let topology = Topology {
            surfaces: vec![surf_rec],
            faces: vec![face("f3d:brep:entity#7", "f3d:brep:surface#1", sense)],
            ..Topology::default()
        };
        let (mut ir, definition) = base_ir(vec![base, datum], Some((&base_id, topology)));
        let mut records = Records::default();
        records.design_parameter_scopes.push(scope);
        records
            .design_face_operands
            .push(face_operand(101, 0, vec![7]));
        let mut marks = vec![Mark {
            owner: MarkOwner::Feature(datum_id.clone()),
            field: "value.element.value.inputs.0.reference.value.picks.value.0.witness".to_owned(),
            exactness: Exactness::Inferred,
        }];
        let mut losses = vec![F3dLossCode::WorkPlaneOffsetParentInferred
            .note(format!(
                "feature {datum_id}: the plane states its offset from its parent plane"
            ))
            .about(&datum_id)];
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &ScopeHistories::default(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut marks,
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::Datum(datum) = &ir.design.features[1].definition.operation else {
            panic!("expected datum")
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("expected plane")
        };
        let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
            panic!("expected picks")
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("expected named picks")
        };
        (members.as_slice()[0].clone(), losses, marks)
    };

    let (pick, losses, marks) = run_case(
        Point3::new(3.0, -4.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Sense::Forward,
        true,
    );
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#7").unwrap()
        )])
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert!(marks.iter().all(|m| m.exactness != Exactness::Inferred));
    assert!(marks.iter().any(|m| {
        m.field == "value.element.value.inputs.0.reference.value.picks.value.0.resolved"
            && m.exactness == Exactness::Derived
    }));

    let (pick, losses, _) = run_case(
        Point3::new(0.0, 0.0, 5.0),
        Vector3::new(0.0, 0.0, -1.0),
        Sense::Reversed,
        true,
    );
    assert!(pick.resolved.is_some());
    assert!(losses.is_empty(), "{losses:?}");

    for (label, origin, normal, sense, planar) in [
        (
            "opposite outward normal",
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, -1.0),
            Sense::Forward,
            true,
        ),
        (
            "offset mismatch",
            Point3::new(0.0, 0.0, 6.0),
            Vector3::new(0.0, 0.0, 1.0),
            Sense::Forward,
            true,
        ),
        (
            "non-planar surface",
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Sense::Forward,
            false,
        ),
    ] {
        let (pick, losses, marks) = run_case(origin, normal, sense, planar);
        assert!(pick.resolved.is_none(), "{label}");
        assert!(pick.native.is_none(), "{label}");
        assert!(
            losses
                .iter()
                .any(|l| l.code == F3dLossCode::WorkPlaneOffsetParentInferred.kind()),
            "{label}: {losses:?}"
        );
        assert!(
            !losses
                .iter()
                .any(|l| l.code == F3dLossCode::FeatureDatumElementUnresolved.kind()),
            "{label}: {losses:?}"
        );
        assert!(marks.iter().any(|m| m.exactness == Exactness::Inferred));
    }
}

#[test]
fn a_decal_target_binds_its_face_with_its_own_assumption() {
    for ranked in [false, true] {
        let base = feature(
            "f3d:model:feature#base",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let mut scope = scope_at(DesignFeatureKind::Decal, SCOPE);
        scope.datum_inputs = vec![DesignDatumInput {
            record_index: 101,
            entity: Some(checked_face(7, ranked)),
            point_native_id: None,
            sketch_scope_record_index: None,
            position: None,
        }];
        let operation = json::from_value(cadmpeg_core::json!({
            "kind": "decal", "value": {
                "image": "f3d:model:asset#image",
                "faces": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
                    "target": {"kind": "native", "value": {}},
                    "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                }]}},
                "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap();
        let decal = feature("f3d:model:feature#decal", Some(&scope.id), operation);
        let base_id = base.id.clone();
        let topology = Topology {
            faces: vec![bare_face("f3d:brep:entity#7")],
            ..Topology::default()
        };
        let (mut ir, definition) = base_ir(vec![base, decal], Some((&base_id, topology)));
        let mut records = Records::default();
        records.design_parameter_scopes.push(scope);
        let mut losses = Vec::new();
        let mut marks = Vec::new();
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &ScopeHistories::default(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut marks,
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::Decal(decal) = &ir.design.features[1].definition.operation else {
            panic!("expected Decal")
        };
        let Picks::Named(members) = &decal.faces.picks else {
            panic!("expected named picks")
        };
        assert_binds(
            &members.as_slice()[0],
            &losses,
            EntityRef::Face(FaceId::mint("f3d:brep:entity#7").unwrap()),
            F3dLossCode::FeatureDecalTargetAssumed,
        );
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::FeatureDatumRecipeAssumed.kind()));
        let stated = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureDecalTargetAssumed.kind())
            .count();
        assert_eq!(stated, 1);
        assert!(marks
            .iter()
            .any(|mark: &Mark| mark.field.ends_with(".resolved")
                && mark.exactness == Exactness::Inferred));
    }
}
