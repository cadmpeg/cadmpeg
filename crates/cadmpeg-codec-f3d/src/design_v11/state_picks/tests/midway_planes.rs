// SPDX-License-Identifier: Apache-2.0

use super::loft_sections::{edge_identity_operand, vertex_operand};
use super::*;
use crate::design_v11::body::tests::entity;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_ir::design::construction::kinds::Plane;
use cadmpeg_ir::design::construction::{Construction, InputReference};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::{DefinitionRef, Members, Ordered, PickContext, Picked};
use cadmpeg_ir::geometry::{
    analytic::PlaneSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralSurfaceId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

/// A face of the input state: its slot, a point, and its normal, or no plane.
type StoredFace = (i64, Option<([f64; 3], [f64; 3])>);

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// Whether the roles of a plane with one input of `relation` over two picks
/// stay unchecked, and how many of the picks keep their native identity. The
/// picks select the slots `first` and `second` of the state that holds
/// `faces`; the solved plane holds `origin` with the normal `normal`.
fn unchecked(
    relation: &str,
    faces: &[StoredFace],
    picks: (&[i64], &[i64]),
    solved: ([f64; 3], [f64; 3]),
) -> (bool, usize) {
    let losses = losses(relation, faces, picks, solved, [false; 2], 1);
    let kept = count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked);
    assert!((1..=2).contains(&kept), "the loss of another plane stays");
    (
        kept == 2,
        count(&losses, F3dLossCode::FeatureDatumElementUnresolved),
    )
}

fn count(losses: &[LossNote], code: F3dLossCode) -> usize {
    let kind = code.kind();
    losses.iter().filter(|loss| loss.code == kind).count()
}

/// The losses of `copies` equal planes, each with the unchecked roles before
/// the walk, and of one other plane. Where `candidates` holds for a pick, its
/// recipe selects no face and refers to the faces of the slots.
fn losses(
    relation: &str,
    faces: &[StoredFace],
    picks: (&[i64], &[i64]),
    solved: ([f64; 3], [f64; 3]),
    candidates: [bool; 2],
    copies: usize,
) -> Vec<LossNote> {
    edited_losses(
        relation,
        faces,
        picks,
        solved,
        candidates,
        copies,
        &Edits::default(),
    )
}

/// Changes to the input of the walk.
struct Edits<'a> {
    plane: &'a dyn Fn(&mut Construction<Plane>),
    records: &'a dyn Fn(&mut Records),
    ir: &'a dyn Fn(&mut CadIr),
}

impl Default for Edits<'_> {
    fn default() -> Self {
        Self {
            plane: &|_| {},
            records: &|_| {},
            ir: &|_| {},
        }
    }
}

fn edited_losses(
    relation: &str,
    faces: &[StoredFace],
    (first, second): (&[i64], &[i64]),
    (origin, normal): ([f64; 3], [f64; 3]),
    candidates: [bool; 2],
    copies: usize,
    edits: &Edits<'_>,
) -> Vec<LossNote> {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::WorkPlane, SCOPE);
    let axis = if normal[2].abs() < 0.5 { Z } else { X };
    let pick = |record: i64| {
        cadmpeg_core::json!({
            "target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}
        })
    };
    let point = |[x, y, z]: [f64; 3]| cadmpeg_core::json!({"x": x, "y": y, "z": z});
    let mut operation: FeatureOperation = json::from_value(cadmpeg_core::json!({
        "kind": "datum", "value": {
            "element": {"kind": "plane", "value": {
                "inputs": [{
                    "role": {"subject": "whole", "relation": {"kind": relation}},
                    "reference": {"kind": "picks", "value": {
                        "at": {"kind": "input"},
                        "picks": {"kind": "named", "value": [pick(101), pick(102)]}
                    }}
                }],
                "after": [],
                "resolved": {
                    "origin": point(origin), "normal": point(normal), "x_axis": point(axis)
                },
                "resolved_in": {}
            }}, "native_options": {}, "source_settings": {}
        }
    }))
    .unwrap();
    let FeatureOperation::Datum(datum) = &mut operation else {
        unreachable!()
    };
    let DatumElement::Plane(plane) = &mut datum.element else {
        unreachable!()
    };
    (edits.plane)(plane);
    let planes = (0..copies)
        .map(|copy| {
            let id = format!("f3d:model:feature#datum-{copy}");
            feature(&id, Some(&scope.id), operation.clone())
        })
        .collect::<Vec<_>>();
    let base_id = base.id.clone();
    let vector = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
    let topology = Topology {
        surfaces: faces
            .iter()
            .map(|(slot, plane)| Surface {
                id: SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap(),
                geometry: SurfaceGeometry::Solved(match plane {
                    Some(([x, y, z], normal)) => SolvedSurfaceGeometry::Plane(
                        PlaneSurface::try_new(
                            Point3::new(*x, *y, *z),
                            vector(*normal),
                            vector(if normal[2].abs() < 0.5 { Z } else { X }),
                        )
                        .unwrap(),
                    ),
                    None => SolvedSurfaceGeometry::Unknown { record: None },
                }),
                source_object: None,
            })
            .collect(),
        faces: faces
            .iter()
            .map(|(slot, _)| Face {
                id: FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
                shell: ShellId::mint("f3d:brep:shell#1").unwrap(),
                surface: SurfaceId::mint(format!("f3d:brep:surface#{slot}")).unwrap(),
                sense: Sense::Forward,
                loops: FaceLoops::Unspecified { loops: Vec::new() },
                name: None,
                color: None,
                tolerance: None,
            })
            .collect(),
        ..Topology::default()
    };
    let roles = F3dLossCode::WorkPlaneInputRolesUnchecked;
    let mut losses = planes
        .iter()
        .map(|plane| plane.id.as_str())
        .chain(["f3d:model:feature#datum"])
        .map(|id| {
            roles.note(format!(
                "feature {id}: the plane states the roles of its inputs"
            ))
        })
        .collect::<Vec<_>>();
    let features = std::iter::once(base).chain(planes).collect();
    let (mut ir, definition) = base_ir(features, Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    for (record, ordinal, slots, candidates) in [
        (101, 0, first, candidates[0]),
        (102, 1, second, candidates[1]),
    ] {
        let selected = if candidates {
            Vec::new()
        } else {
            slots.to_vec()
        };
        let mut operand = face_operand(record, ordinal, selected);
        if candidates {
            operand.recipe_program = vec![0, -1];
            operand.candidate_faces = slots
                .iter()
                .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
                .collect();
        }
        records.design_face_operands.push(operand);
    }
    (edits.records)(&mut records);
    (edits.ir)(&mut ir);
    let batch = batch_walk(ir.clone(), &records, &definition, losses.clone());
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    if let Some((batch_ir, batch_losses)) = batch {
        assert_eq!(batch_losses, losses);
        assert_eq!(batch_ir.design.features, ir.design.features);
    }
    losses
}

/// The document and the losses of the walk of `definition` in a batch with a scope that holds
/// no feature. `None` where no helper thread is free for a batch.
fn batch_walk(
    mut ir: CadIr,
    records: &Records,
    definition: &ProductDefinitionId,
    mut losses: Vec<LossNote>,
) -> Option<(CadIr, Vec<LossNote>)> {
    use super::super::{
        apply_scope_outcome, walk_batch_with_base, ScopePickRequest, SharedBaseGeometry,
    };
    let empty = ProductDefinitionId::mint("f3d:model:product-definition#empty").unwrap();
    let (histories, consumed) = (HashMap::new(), BTreeMap::new());
    let moved = BTreeSet::new();
    let requests = [definition, &empty].map(|scope_definition| ScopePickRequest {
        scope_definition,
        inputs: Inputs {
            scope_histories: &histories,
            body_tails: &[],
            bound_move_faces: &moved,
        },
        head_consumed: &consumed,
    });
    let base = SharedBaseGeometry::new(&ir.geometry);
    let outcomes = walk_batch_with_base(&mut ir, &base, records, &requests).unwrap()?;
    for (request, outcome) in requests.iter().zip(outcomes) {
        apply_scope_outcome(
            &mut ir,
            &base,
            records,
            request,
            outcome,
            &mut Vec::new(),
            &mut losses,
        );
    }
    Some((ir, losses))
}

#[test]
fn a_plane_midway_between_its_two_faces_has_checked_roles() {
    for (label, faces, solved) in [
        (
            "parallel faces",
            [
                (7, Some(([0.0, 3.0, 1.0], X))),
                (8, Some(([10.0, -2.0, 4.0], X))),
            ],
            ([5.0, 9.0, 9.0], X),
        ),
        (
            "opposite normals",
            [
                (7, Some(([0.0, 0.0, 0.0], X))),
                (8, Some(([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0]))),
            ],
            ([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        ),
    ] {
        assert_eq!(
            unchecked("midway", &faces, (&[7], &[8]), solved),
            (false, 0),
            "{label}"
        );
    }
}

#[test]
fn a_pick_of_several_faces_in_one_plane_checks_the_roles_and_stays_native() {
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([0.0, 50.0, 0.0], [-1.0, 0.0, 0.0]))),
        (9, Some(([10.0, 0.0, 0.0], X))),
        (10, Some(([10.0, 0.0, 70.0], X))),
    ];
    assert_eq!(
        unchecked("midway", &faces, (&[7, 8], &[9, 10]), ([5.0, 0.0, 0.0], X)),
        (false, 2)
    );
}

#[test]
fn referenced_candidates_prove_the_roles_with_an_assumption() {
    let absent = 99;
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([0.0, 50.0, 0.0], [-1.0, 0.0, 0.0]))),
        (9, Some(([10.0, 0.0, 0.0], X))),
        (10, Some(([10.0, 0.0, 70.0], X))),
    ];
    let proven = |picks: (&[i64], &[i64]), candidates: [bool; 2], at: f64| {
        let losses = losses("midway", &faces, picks, ([at, 0.0, 0.0], X), candidates, 1);
        let notes = |code: F3dLossCode| {
            ["first input", "second input"].map(|input| {
                losses
                    .iter()
                    .any(|loss| loss.code == code.kind() && loss.message.contains(input))
            })
        };
        (
            count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked) == 1,
            notes(F3dLossCode::FeatureDatumReferencedFaceAssumed),
            notes(F3dLossCode::FeatureDatumRecipeAssumed),
        )
    };
    let none = [false; 2];
    let pair: (&[i64], &[i64]) = (&[7, 8, absent], &[9, 10]);
    assert_eq!(proven(pair, [true; 2], 5.0), (true, [true; 2], none));
    assert_eq!(proven(pair, [true; 2], 5.1), (false, none, none));
    let selected: (&[i64], &[i64]) = (&[7, 8], &[9, 10]);
    assert_eq!(proven(selected, [false; 2], 5.0), (true, none, [true; 2]));
    assert_eq!(
        proven(selected, [false, true], 5.0),
        (true, [false, true], [true, false])
    );
    assert_eq!(
        proven((&[7], &[9, 10]), [false, true], 5.0),
        (true, [false, true], none)
    );
}

/// The input state of the picks stores the faces 7 and 8, and the solved plane
/// lies midway between them.
fn proven_with(edits: &Edits<'_>) -> bool {
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([10.0, 0.0, 0.0], X))),
    ];
    let losses = edited_losses(
        "midway",
        &faces,
        (&[7], &[8]),
        ([5.0, 0.0, 0.0], X),
        [false; 2],
        1,
        edits,
    );
    count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked) == 1
}

fn picks(plane: &mut Construction<Plane>) -> &mut Picks<Ordered> {
    let Some(InputReference::Picks(selection)) = &mut plane.inputs[0].reference else {
        unreachable!()
    };
    &mut selection.picks
}

fn replace_picks(plane: &mut Construction<Plane>, edit: &dyn Fn(&mut Vec<Picked>)) {
    let held = picks(plane);
    let Picks::Named(members) = &*held else {
        unreachable!()
    };
    let mut members = members.as_slice().to_vec();
    edit(&mut members);
    *held = Picks::Named(Members::new(members).unwrap());
}

#[test]
fn a_plane_without_two_plain_picks_and_a_solved_frame_keeps_unchecked_roles() {
    let plane = |edit: &dyn Fn(&mut Construction<Plane>)| {
        proven_with(&Edits {
            plane: edit,
            ..Edits::default()
        })
    };
    assert!(plane(&|_| {}));
    assert!(!plane(&|plane| plane.resolved = None));
    assert!(!plane(&|plane| replace_picks(plane, &|picks| {
        picks.pop();
    })));
    assert!(!plane(&|plane| replace_picks(plane, &|picks| {
        picks.push(
            json::from_value(cadmpeg_core::json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [103]}}
            }))
            .unwrap(),
        );
    })));
    assert!(!plane(&|plane| *picks(plane) = Picks::Unread));
    assert!(!plane(&|plane| replace_picks(plane, &|picks| {
        picks[0].target = PickTarget::SketchEntity(
            cadmpeg_ir::design::ids::SketchEntityId::mint("f3d:model:sketch-entity#1").unwrap(),
        );
    })));
    assert!(!plane(&|plane| replace_picks(plane, &|picks| {
        picks[0].context = Some(PickContext::Definition(DefinitionRef {
            definition: ProductDefinitionId::mint("f3d:model:product-definition#1").unwrap(),
            configuration: None,
        }));
    })));
    for resolved in [
        EntityRef::Edge(EdgeId::mint("f3d:brep:entity#1").unwrap()),
        EntityRef::Vertex(VertexId::mint("f3d:brep:entity#1").unwrap()),
        EntityRef::Body(BodyId::mint("f3d:brep:entity#1").unwrap()),
    ] {
        assert!(
            !plane(&|plane| replace_picks(plane, &|picks| {
                picks[0].resolved = Some(vec![resolved.clone()]);
            })),
            "{resolved:?}"
        );
    }
}

/// The evaluation of the input state, with its faces moved by `x` along X, as
/// the state after the second feature.
fn later_state(ir: &mut CadIr, x: f64) {
    let mut later = ir.design.evaluations[0].clone();
    let after = ir.design.features[1].id.clone();
    later.id = EvaluationId::mint("f3d:eval:evaluation#after-2").unwrap();
    later.of = Evaluated::State(Position::After(Member::Feature(after)));
    for surface in &mut later.content.as_mut().unwrap().delta.records.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            unreachable!()
        };
        let at = plane.origin().get();
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(at.x + x, at.y, at.z),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ));
    }
    ir.design.evaluations.push(later);
}

#[test]
fn a_face_that_another_state_stores_on_another_plane_proves_nothing() {
    for (moved, proven) in [(0.0, true), (3.0, false)] {
        assert_eq!(
            proven_with(&Edits {
                ir: &|ir| later_state(ir, moved),
                ..Edits::default()
            }),
            proven,
            "{moved}"
        );
    }
    assert!(!proven_with(&Edits {
        ir: &|ir| {
            later_state(ir, 0.0);
            let records = &mut ir.design.evaluations[1]
                .content
                .as_mut()
                .unwrap()
                .delta
                .records;
            let other = records.surfaces[1].id.clone();
            records.faces[0].surface = other;
        },
        ..Edits::default()
    }));
}

/// The first surface of `evaluation` loses its readable geometry.
fn unread_surface(evaluation: &mut Evaluation) {
    let records = &mut evaluation.content.as_mut().unwrap().delta.records;
    records.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
}

#[test]
fn a_face_whose_surface_one_state_does_not_state_proves_nothing() {
    for unread in [0, 1] {
        assert!(
            !proven_with(&Edits {
                ir: &|ir| {
                    later_state(ir, 0.0);
                    unread_surface(&mut ir.design.evaluations[unread]);
                },
                ..Edits::default()
            }),
            "state {unread}"
        );
    }
}

#[test]
fn a_surface_that_the_base_geometry_does_not_solve_proves_nothing() {
    for (solved, proven) in [(true, true), (false, false)] {
        assert_eq!(
            proven_with(&Edits {
                ir: &|ir| {
                    let records = &ir.design.evaluations[0].content.as_ref().unwrap().delta;
                    let mut surface = records.records.surfaces[0].clone();
                    if !solved {
                        surface.geometry = SurfaceGeometry::Procedural {
                            construction: ProceduralSurfaceId::mint("f3d:brep:procedural#7")
                                .unwrap(),
                            cache: None,
                        };
                    }
                    ir.geometry.surfaces.push(surface);
                },
                ..Edits::default()
            }),
            proven,
            "{solved}"
        );
    }
}

#[test]
fn a_slot_of_two_faces_in_the_input_states_proves_nothing() {
    for (second_face, proven) in [(false, true), (true, false)] {
        assert_eq!(
            proven_with(&Edits {
                ir: &|ir| {
                    let mut state = ir.design.evaluations[0].clone();
                    state.id = EvaluationId::mint("f3d:eval:evaluation#second").unwrap();
                    if second_face {
                        let faces = &mut state.content.as_mut().unwrap().delta.records.faces;
                        let mut face = faces[0].clone();
                        face.id = FaceId::mint("f3d:brep/other/brep:entity#7").unwrap();
                        faces.push(face);
                    }
                    ir.design.evaluations.push(state);
                },
                ..Edits::default()
            }),
            proven,
            "{second_face}"
        );
    }
}

#[test]
fn a_candidate_that_one_input_state_does_not_hold_proves_nothing() {
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([10.0, 0.0, 0.0], X))),
    ];
    for (dropped, kept) in [(false, 1), (true, 2)] {
        let losses = edited_losses(
            "midway",
            &faces,
            (&[7], &[8]),
            ([5.0, 0.0, 0.0], X),
            [true; 2],
            1,
            &Edits {
                ir: &|ir| {
                    let mut state = ir.design.evaluations[0].clone();
                    state.id = EvaluationId::mint("f3d:eval:evaluation#second").unwrap();
                    if dropped {
                        let faces = &mut state.content.as_mut().unwrap().delta.records.faces;
                        faces.remove(0);
                    }
                    ir.design.evaluations.push(state);
                },
                ..Edits::default()
            },
        );
        assert_eq!(
            count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked),
            kept,
            "{dropped}"
        );
    }
}

#[test]
fn a_record_with_another_operand_proves_nothing() {
    let proven = |edit: &dyn Fn(&mut Records)| {
        proven_with(&Edits {
            records: edit,
            ..Edits::default()
        })
    };
    let body = |face: Option<i64>| {
        let mut draft = body_recipe(101, 0, None).into_draft();
        draft.resolved_face_slot = face;
        DesignBodyRecipeOperand::try_new(draft).unwrap()
    };
    assert!(proven(&|records| {
        records.design_body_recipe_operands.push(body(Some(7)));
    }));
    let others: [(&str, &dyn Fn(&mut Records)); 8] = [
        ("operand group", &|records| {
            records.design_construction_operand_groups.push(group(
                0,
                100,
                &[101],
                DesignOperandRole::BODIES_A,
            ));
        }),
        ("body", &|records| {
            records.design_body_recipe_operands.push(body(None));
        }),
        ("body recipe of another face", &|records| {
            records.design_body_recipe_operands.push(body(Some(8)));
        }),
        ("face", &|records| {
            records
                .design_face_operands
                .push(face_operand(101, 0, Vec::new()));
        }),
        ("edge", &|records| {
            records.design_edge_operands.push(edge_operand(101));
        }),
        ("edge identity", &|records| {
            records
                .design_edge_identity_operands
                .push(edge_identity_operand(101, None));
        }),
        ("entity selection", &|records| {
            records
                .design_entity_selection_operands
                .push(entity(101, 1, None));
        }),
        ("vertex", &|records| {
            records
                .design_edge_treatment_vertex_operands
                .push(vertex_operand(101, None));
        }),
    ];
    for (kind, edit) in others {
        assert!(!proven(edit), "{kind}");
    }
}

/// An edge operand whose recipe selects no edge.
fn edge_operand(record: u32) -> DesignEdgeOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-edge-operand#{record}"),
        "scope_record_index": SCOPE,
        "scope_reference_ordinal": 0,
        "record_index": record,
        "byte_offset": 0,
        "class_tag": "350",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": record + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:construction-recipe#{}", record + 3),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [],
        "changed_boundary_edge_slots": [],
        "deleted_boundary_edge_slots": [],
        "next_record_index": record + 4,
        "next_byte_offset": 160
    }))
    .unwrap()
}

#[test]
fn each_of_many_planes_loses_its_unchecked_roles() {
    const PLANES: usize = 40;
    let faces = [
        (7, Some(([0.0, 0.0, 0.0], X))),
        (8, Some(([10.0, 0.0, 0.0], X))),
    ];
    for (at, kept) in [(5.0, 1), (5.1, PLANES + 1)] {
        let losses = losses(
            "midway",
            &faces,
            (&[7], &[8]),
            ([at, 0.0, 0.0], X),
            [false; 2],
            PLANES,
        );
        assert_eq!(
            count(&losses, F3dLossCode::WorkPlaneInputRolesUnchecked),
            kept
        );
    }
}

#[test]
fn a_record_with_another_operand_or_conflicting_faces_has_no_sole_faces() {
    use super::super::{BodyRecipeSlots, OperandSlots};
    let records = Records::default();
    let key = (STREAM, SCOPE, 101);
    let read = |edit: &dyn Fn(&mut OperandSlots<'_>)| {
        let mut slots = OperandSlots::new(&records, &HashMap::new(), &mut Vec::new());
        slots.faces.insert(key, Some((vec![7], false)));
        slots.datum_face_candidates.insert(key, Some(vec![8]));
        edit(&mut slots);
        slots.sole_faces(key)
    };
    let recipe = |body, face| Some(BodyRecipeSlots { body, face });
    assert_eq!(read(&|_| {}), Some((vec![7], false)));
    assert_eq!(
        read(&|slots| {
            slots.faces.remove(&key);
        }),
        Some((vec![8], true))
    );
    assert_eq!(
        read(&|slots| {
            slots.faces.remove(&key);
            slots.bodies.insert(key, recipe(None, Some(8)));
        }),
        Some((vec![8], true))
    );
    assert_eq!(
        read(&|slots| {
            slots.bodies.insert(key, recipe(None, Some(7)));
        }),
        Some((vec![7], false))
    );
    let refused: [&dyn Fn(&mut OperandSlots<'_>); 14] = [
        &|slots| {
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.remove(&key);
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.remove(&key);
            slots.datum_face_candidates.insert(key, None);
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.remove(&key);
            slots.datum_face_candidates.remove(&key);
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.insert(key, Some((vec![7, 8], false)));
            slots.bodies.insert(key, recipe(None, Some(7)));
        },
        &|slots| {
            slots.other_operands.insert(key);
        },
        &|slots| {
            slots.faces.insert(key, Some((vec![7], true)));
        },
        &|slots| {
            slots.edges.insert(key, Some((vec![1], false)));
        },
        &|slots| {
            slots.edges.insert(key, None);
        },
        &|slots| {
            slots.vertices.insert(key, Some((vec![1], false)));
        },
        &|slots| {
            slots.bodies.insert(key, recipe(Some(1), None));
        },
        &|slots| {
            slots.bodies.insert(key, None);
        },
        &|slots| {
            slots.faces.insert(key, None);
            slots.bodies.insert(key, recipe(None, Some(9)));
        },
        &|slots| {
            slots.faces.remove(&key);
            slots.datum_face_candidates.insert(key, None);
        },
    ];
    for (ordinal, edit) in refused.into_iter().enumerate() {
        assert_eq!(read(edit), None, "{ordinal}");
    }
}

#[test]
fn a_plane_that_its_two_picks_do_not_prove_keeps_unchecked_roles() {
    let first = (7, Some(([0.0, 0.0, 0.0], X)));
    let second = (8, Some(([10.0, 0.0, 0.0], X)));
    let middle = ([5.0, 0.0, 0.0], X);
    let pair: (&[i64], &[i64]) = (&[7], &[8]);
    let half = 0.5_f64.sqrt();
    for (label, relation, faces, picks, solved) in [
        (
            "a bisecting plane of faces that meet",
            "midway",
            vec![first, (8, Some(([0.0, 0.0, 0.0], Y)))],
            pair,
            ([0.0, 0.0, 6.0], [half, -half, 0.0]),
        ),
        (
            "another relation",
            "coincident",
            vec![first, second],
            pair,
            middle,
        ),
        (
            "beside the middle",
            "midway",
            vec![first, second],
            pair,
            ([5.1, 0.0, 0.0], X),
        ),
        (
            "across the faces",
            "midway",
            vec![first, second],
            pair,
            ([5.0, 0.0, 0.0], Y),
        ),
        (
            "two faces of one plane",
            "midway",
            vec![first, (8, Some(([0.0, 9.0, 0.0], X)))],
            pair,
            ([0.0, 0.0, 0.0], X),
        ),
        (
            "a face without a plane",
            "midway",
            vec![first, (8, None)],
            pair,
            middle,
        ),
        (
            "a pick of two planes",
            "midway",
            vec![first, second, (9, Some(([11.0, 0.0, 0.0], X)))],
            (&[7], &[8, 9]),
            middle,
        ),
        (
            "a selected face that the input state does not hold",
            "midway",
            vec![first, second],
            (&[7, 99], &[8]),
            middle,
        ),
        (
            "a pick of no live face",
            "midway",
            vec![first, second],
            (&[7], &[99]),
            middle,
        ),
    ] {
        assert!(unchecked(relation, &faces, picks, solved).0, "{label}");
    }
}
