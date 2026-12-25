// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::face_operand_history::{
    bind_historical_face_operand_candidates, FaceOperandCaches, FaceOperandTransition,
};
use crate::history::fallback_face::Withdrawals;
use crate::history_records::fast_map::FastMap;
use crate::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense,
    HeldTopologies,
};
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::extrusion::{extrusion, travel};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SketchId;

mod across_travel;

const LINEAR_TOLERANCE: f64 = 1.0e-8;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

const GROUP: &str = "f3d:test:group#1448";

/// An extrusion to the faces of the group, at `offset` from them.
fn to_face(offset: f64) -> TravelSides {
    TravelSides::One(TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    })
}

/// The fixture starts at 7.5 above the plane of the sketch and ends 1.5 below
/// its face.
pub(super) fn fixture() -> (
    ExtrudeTravel,
    Sketch,
    DesignParameterScope,
    DesignConstructionOperandGroup,
    DesignFaceOperand,
) {
    let mut scope = DesignParameterScope::empty(
        "f3d:test:scope#1424",
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        1424,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(22);
        })
        .unwrap();
    let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id":"f3d:test:group#1448","scope_record_index":1424,"scope_reference_ordinal":0,
        "record_index":1448,"byte_offset":0,"class_tag":"338","members":[1451],"member_offsets":[0],
        "frame":{"member_count_offset":0,"opaque_index":1,"opaque_index_offset":18,
            "opaque_scalar":0.0,"opaque_scalar_offset":22,"variant":false},
        "role":0x0000_0011_0000_0000_u64,"extrude_role":"faces","extrude_face_role":"termination",
        "role_offset":0,"paired_class_tag":"261","paired_byte_offset":0
    }))
    .unwrap();
    let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
        "id":"f3d:test:face-operand#272639","scope_record_index":1424,"scope_reference_ordinal":1,
        "group_record_index":1448,"group_member_ordinal":0,"record_index":1451,"byte_offset":0,
        "class_tag":"283","paired_byte_offset":12,"paired_class_tag":"258",
        "recipe_record_index":1454,"recipe_record_byte_offset":24,"recipe_id":"f3d:test:recipe#305",
        "recipe_prefix_offset":35,"recipe_prefix_bytes":"","recipe_references":[],
        "recipe_kind":"bounded_face","recipe_program_offset":0,"recipe_program":[0,-1,2],
        "recipe_node_offsets":[],"recipe_nodes":[],"next_record_index":1456,"next_byte_offset":36
    }))
    .unwrap();
    operand.recipe_references = vec![DesignRecipeReference {
        selector: 1,
        selector_offset: 0,
        token: "2".into(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference: 305,
        design_reference_offset: 0,
        candidate_faces: vec![crate::ids::brep_face_id(3484)],
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }];
    operand.candidate_faces = vec![
        crate::ids::brep_face_id(3465),
        crate::ids::brep_face_id(3484),
    ];
    operand.preceding_candidate_faces = vec![crate::ids::brep_face_id(3465)];
    operand.unreferenced_candidate_faces = operand.preceding_candidate_faces.clone();
    let sketch = Sketch {
        id: SketchId::mint("f3d:test:sketch#180").unwrap(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Default::default(),
        native_ref: None,
    };
    let mut travel = travel(DesignExtrudeOperation::Join, to_face(-1.5));
    travel.start = TravelStart::Offset(7.5);
    (travel, sketch, scope, group, operand)
}

pub(super) fn add_plane(topology: &mut AsmHistoricalTopology, face: i64, z: f64) {
    topology.faces.push(face);
    topology.surfaces.push(face + 10000);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: face + 10000,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface: face + 10000,
        origin: Point3::new(0.0, 0.0, z),
        normal: Vector3::new(0.0, 0.0, 1.0),
    });
}

pub(super) fn state(
    id: i64,
    mut topology: AsmHistoricalTopology,
) -> crate::test_support::history::State {
    topology.faces.sort_unstable();
    topology.surfaces.sort_unstable();
    topology.face_surfaces.sort_by_key(|binding| binding.entity);
    topology.surface_planes.sort_by_key(|plane| plane.surface);
    let versions = topology
        .faces
        .iter()
        .chain(&topology.surfaces)
        .map(|slot| AsmEntityVersion {
            entity_ref: *slot,
            record_ref: *slot,
        })
        .collect();
    (
        AsmDeltaState {
            id: format!("f3d:history:state#{id}"),
            parent: "f3d:history".into(),
            byte_offset: 0,
            state_id: id,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref: None,
            node_index: id,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        },
        Some(topology),
        versions,
    )
}

fn run(ambiguous: bool, cap: f64) -> (Target, Vec<i64>, Vec<LossNote>) {
    run_configured(ambiguous, cap, None, |_, _, _| {})
}

fn run_configured(
    ambiguous: bool,
    cap: f64,
    terminal_cap: Option<f64>,
    configure: impl FnOnce(&mut Extrusion<'_>, &mut DesignFaceOperand, &mut AsmHistoricalTopology),
) -> (Target, Vec<i64>, Vec<LossNote>) {
    let (target, slots, losses) = run_steps(ambiguous, (cap, terminal_cap), false, configure);
    (target.unwrap(), slots, losses)
}

/// Run the target step, after the history binding of the operand where
/// `history_binding`. The losses are those of both steps.
fn run_steps(
    ambiguous: bool,
    (cap, terminal_cap): (f64, Option<f64>),
    history_binding: bool,
    configure: impl FnOnce(&mut Extrusion<'_>, &mut DesignFaceOperand, &mut AsmHistoricalTopology),
) -> (Option<Target>, Vec<i64>, Vec<LossNote>) {
    let (travel, sketch, scope, group, mut operand) = fixture();
    operand.resolved_active_face = Some(crate::ids::brep_face_id(3465));
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut extrusion = extrusion(&scope, profile, travel);
    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 3465, 0.0);
    add_plane(&mut before, 3484, 20.0);
    if ambiguous {
        add_plane(&mut before, 3486, 20.0);
        operand.recipe_references[0]
            .candidate_faces
            .push(crate::ids::brep_face_id(3486));
    }
    configure(&mut extrusion, &mut operand, &mut before);
    let mut after = before.clone();
    add_plane(&mut after, 394, cap);
    if let Some(cap) = terminal_cap {
        add_plane(&mut after, 395, cap);
    }
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![state(22, after), state(6, before)],
    );
    let histories = [history];
    let groups = [group];
    let mut withdrawals = Withdrawals::default();
    if history_binding {
        let [current, previous] = histories[0].states() else {
            panic!("expected two states")
        };
        bind_historical_face_operand_candidates(
            &mut operand,
            &FaceOperandTransition {
                scope: &scope,
                history: &histories[0],
                state: current,
                previous,
                topology: &histories[0].topology(previous).unwrap(),
                held: &HeldTopologies::new(&histories),
            },
            &groups,
            &FastMap::default(),
            &mut FaceOperandCaches::default(),
            &mut withdrawals,
        )
        .unwrap();
    }
    let Withdrawals {
        mut losses,
        mut own_names,
        ..
    } = withdrawals;
    let normals = HashMap::from([(scope.id.clone(), sketch.frame.normal.get())]);
    let (mut targets, target_losses) = bind(
        std::slice::from_ref(&extrusion),
        &[sketch],
        &normals,
        &mut Inputs {
            places: &HashMap::new(),
            groups: &groups,
            operands: std::slice::from_mut(&mut operand),
            own_names: &mut own_names,
            histories: &histories,
            scope_histories: &HashMap::new(),
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
        },
    )
    .unwrap();
    losses.extend(OwnNameFace::charge(
        &own_names,
        std::slice::from_ref(&operand),
    ));
    losses.extend(target_losses);
    let face = targets.remove(&scope.id);
    (face, operand.resolved_face_slots, losses)
}

/// The group keeps no target face, and one loss states it.
#[track_caller]
fn assert_unresolved_target(face: &Target, slots: &[i64], losses: &[LossNote]) {
    assert_eq!(
        *face,
        Target {
            group: "f3d:test:group#1448".into(),
            face: None,
        }
    );
    assert!(slots.is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn recipe_candidate_with_stored_offset_cap_wins_over_preceding_candidate() {
    let (face, slots, losses) = run(false, 18.5);
    assert_eq!(face.face, Some((6, 3484)));
    assert_eq!(slots, [3484]);
    assert!(losses.is_empty());
}

#[test]
fn conflicting_candidates_without_unique_cap_agreement_stay_native() {
    for (ambiguous, cap) in [(true, 18.5), (false, 17.0)] {
        let (face, slots, losses) = run(ambiguous, cap);
        assert_unresolved_target(&face, &slots, &losses);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.extrude-target-disputed"
        );
    }
}

#[test]
fn termination_binding_uses_resolved_recipe_slot_over_derived_predecessor() {
    let (_, _, scope, group, mut operand) = fixture();
    let mut selection = FaceSelection::Native(group.id.clone());
    super::super::selection::bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[],
    );
    assert_eq!(selection, FaceSelection::Native(group.id.clone()));
    operand.resolved_face_slots = vec![3484];
    super::super::selection::bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[],
    );
    assert_eq!(selection_slots(&selection), Some(vec![3484]));
}

#[test]
fn recipe_target_planes_match_stored_signed_offset_caps() {
    for (target, offset, cap) in [(8.0, 16.0, 24.0), (20.0, -4.0, 16.0), (5.0, 0.0, 5.0)] {
        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, 10, target);
        let cap_plane = AsmHistoricalPlane {
            surface: 20,
            origin: Point3::new(0.0, 0.0, cap),
            normal: Vector3::new(0.0, 0.0, 1.0),
        };
        assert_eq!(
            select_target(
                &BTreeSet::from([10]),
                &before,
                &[&cap_plane],
                Some(Point3::new(0.0, 0.0, 0.0)),
                Vector3::new(0.0, 0.0, 1.0),
                offset,
                (LINEAR_TOLERANCE, ANGULAR_TOLERANCE)
            ),
            Some(10)
        );
    }
}

/// The offset runs along the outward normal of the target face, also when that
/// normal runs against the travel.
#[test]
fn a_target_offset_runs_along_the_outward_normal_of_its_face() {
    for (forward, cap) in [(true, 24.0), (false, 16.0)] {
        for up in [1.0, -1.0] {
            let mut before = AsmHistoricalTopology::default();
            add_plane(&mut before, 10, 20.0);
            before
                .face_senses
                .push(AsmHistoricalFaceSense { face: 10, forward });
            let cap_plane = AsmHistoricalPlane {
                surface: 20,
                origin: Point3::new(0.0, 0.0, cap),
                normal: Vector3::new(0.0, 0.0, 1.0),
            };
            assert_eq!(
                select_target(
                    &BTreeSet::from([10]),
                    &before,
                    &[&cap_plane],
                    None,
                    Vector3::new(0.0, 0.0, up),
                    4.0,
                    (LINEAR_TOLERANCE, ANGULAR_TOLERANCE)
                ),
                Some(10)
            );
        }
    }
}

#[test]
fn stored_caps_preserve_prior_targets_outside_recipe_references() {
    for (target, reversed, native) in [(0.0, false, true), (-10.8, true, false), (0.0, true, false)]
    {
        let (face, slots, losses) =
            run_configured(false, target, None, |extrusion, operand, before| {
                extrusion.travel.start = TravelStart::ProfilePlane;
                extrusion.travel.reversed = Some(reversed);
                extrusion.travel.sides = to_face(0.0);
                if native {
                    operand.resolved_active_face = None;
                }
                before
                    .surface_planes
                    .iter_mut()
                    .find(|plane| plane.surface == 13465)
                    .unwrap()
                    .origin = Point3::new(0.0, 0.0, target);
                operand
                    .preceding_candidate_faces
                    .push(crate::ids::brep_face_id(3484));
                operand.changed_candidate_faces = vec![crate::ids::brep_face_id(3465)];
            });
        assert_eq!(face.face, Some((6, 3465)));
        assert_eq!(slots, [3465]);
        assert!(losses.is_empty());
    }
}

#[test]
fn a_cap_proven_selection_survives_a_second_cap_proven_predecessor() {
    let (face, slots, losses) = run_configured(false, 0.0, None, |extrusion, operand, before| {
        extrusion.travel.start = TravelStart::ProfilePlane;
        extrusion.travel.sides = to_face(0.0);
        before
            .surface_planes
            .iter_mut()
            .find(|plane| plane.surface == 13484)
            .unwrap()
            .origin = Point3::new(0.0, 0.0, 0.0);
        operand.preceding_candidate_faces = vec![crate::ids::brep_face_id(3484)];
    });
    assert_eq!(face.face, Some((6, 3465)));
    assert_eq!(slots, [3465]);
    assert!(losses.is_empty());
}

#[test]
fn termination_binding_preserves_agreeing_recipe_candidates() {
    let (_, _, scope, group, mut operand) = fixture();
    operand.recipe_references[0].candidate_faces = operand.preceding_candidate_faces.clone();
    let mut selection = FaceSelection::Native(group.id.clone());
    super::super::selection::bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[],
    );
    assert_eq!(selection_slots(&selection), Some(vec![3465]));
}

#[test]
fn a_start_cap_does_not_prove_a_target_when_a_separate_terminal_cap_exists() {
    let (face, slots, losses) = run_configured(false, 0.0, Some(20.0), |extrusion, _, before| {
        extrusion.travel.start = TravelStart::ProfilePlane;
        extrusion.travel.sides = to_face(0.0);
        before
            .surface_planes
            .iter_mut()
            .find(|plane| plane.surface == 13484)
            .unwrap()
            .origin = Point3::new(0.0, 0.0, 30.0);
    });
    assert_unresolved_target(&face, &slots, &losses);
}

#[test]
fn a_lateral_plane_with_its_origin_on_a_cap_is_not_a_cap_match() {
    let (face, slots, losses) = run_configured(false, 0.0, None, |extrusion, _, before| {
        extrusion.travel.start = TravelStart::ProfilePlane;
        extrusion.travel.sides = to_face(0.0);
        before
            .surface_planes
            .iter_mut()
            .find(|plane| plane.surface == 13465)
            .unwrap()
            .normal = Vector3::new(1.0, 0.0, 0.0);
    });
    assert_unresolved_target(&face, &slots, &losses);
}

#[test]
fn a_rejected_preceding_target_charges_a_dispute_without_a_sketch() {
    for (historical_profile, changed_preference) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let (face, slots, losses) = run_configured(false, 17.0, None, |extrusion, operand, _| {
            operand.resolved_active_face = None;
            if changed_preference {
                operand
                    .preceding_candidate_faces
                    .push(crate::ids::brep_face_id(3484));
                operand.changed_candidate_faces = vec![crate::ids::brep_face_id(3465)];
            }
            extrusion.profile = if historical_profile {
                ProfileRef::Planar(
                    PlanarProfileRef::historical_faces(
                        6,
                        vec![3465],
                        vec!["f3d:test:profile".into()],
                    )
                    .unwrap(),
                )
            } else {
                ProfileRef::Planar(PlanarProfileRef::Native("f3d:test:profile".into()))
            };
        });
        assert_eq!(face.face, None);
        assert!(slots.is_empty());
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.extrude-target-disputed"
        );
    }
}

/// Run a reversed extrusion from the sketch plane to the recipe whose nodes
/// all hold the first operand, which names `named`. The other operands name
/// lateral planes. Face 3465, the sole preceding candidate, lies in a plane
/// at 20 that the step changes; a further cap lies at `cap`.
fn run_named(named: &[(i64, f64)], cap: f64) -> (Target, Vec<i64>, Vec<LossNote>) {
    run_named_configured(named, cap, |_, _| {})
}

fn run_named_configured(
    named: &[(i64, f64)],
    cap: f64,
    configure: impl FnOnce(&mut DesignFaceOperand, &mut AsmHistoricalTopology),
) -> (Target, Vec<i64>, Vec<LossNote>) {
    run_configured(false, 20.0, Some(cap), |extrusion, operand, before| {
        name_faces(named, extrusion, operand, before);
        configure(operand, before);
    })
}

/// State the reversed extrusion of [`run_named`] and its recipe.
fn name_faces(
    named: &[(i64, f64)],
    extrusion: &mut Extrusion<'_>,
    operand: &mut DesignFaceOperand,
    before: &mut AsmHistoricalTopology,
) {
    extrusion.travel.start = TravelStart::ProfilePlane;
    extrusion.travel.reversed = Some(true);
    extrusion.travel.sides = to_face(0.0);
    let recipe = crate::test_support::history::standard_prefix_operand();
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    operand.recipe_references[0].candidate_faces = named
        .iter()
        .map(|(face, _)| crate::ids::brep_face_id(*face))
        .collect();
    *before = AsmHistoricalTopology::default();
    add_plane(before, 3465, 20.0);
    for &(face, z) in named {
        add_plane(before, face, z);
    }
    for face in 101..=103 {
        add_plane(before, face, 0.0);
        plane_of(before, face).normal = Vector3::new(1.0, 0.0, 0.0);
    }
}

fn plane_of(topology: &mut AsmHistoricalTopology, face: i64) -> &mut AsmHistoricalPlane {
    topology
        .surface_planes
        .iter_mut()
        .find(|plane| plane.surface == face + 10000)
        .unwrap()
}

/// The losses of the history binding and the target step, for a recipe of a
/// changed boundary that names face 100 at -8. Face 101 lies at `beside`.
fn losses_of_a_changed_boundary(cap: f64, beside: f64) -> Vec<LossNote> {
    let (target, slots, losses) = run_steps(
        false,
        (20.0, Some(cap)),
        true,
        |extrusion, operand, before| {
            extrusion.travel.start = TravelStart::ProfilePlane;
            extrusion.travel.reversed = Some(true);
            extrusion.travel.sides = to_face(0.0);
            let recipe = crate::test_support::history::changed_boundary_operand();
            operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
            operand.recipe_references = recipe.recipe_references;
            operand.recipe_program = recipe.recipe_program;
            operand.recipe_nodes = recipe.recipe_nodes;
            *before = crate::test_support::history::tetrahedron_topology();
            before.faces.clear();
            before.surfaces.clear();
            add_plane(before, 3465, 20.0);
            for (face, z) in [(100, -8.0), (101, beside), (102, 5.0), (103, 6.0)] {
                add_plane(before, face, z);
                before
                    .persistent_subentity_tags
                    .push(crate::test_support::history::face_name_tag(
                        face,
                        &format!("face{}", face - 100),
                        &[face - 100],
                    ));
            }
        },
    );
    assert_eq!(slots, [100]);
    assert!(target.is_none());
    losses
}

#[test]
fn a_stored_cap_settles_the_face_that_the_history_binding_takes_by_its_name() {
    let losses = losses_of_a_changed_boundary(-8.0, 4.0);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_named_face_without_an_agreeing_cap_is_charged_once() {
    for (cap, text) in [
        (30.0, "binds no complete counted boundary"),
        (-12.0, "a stored cap agrees with face 101"),
    ] {
        let losses = losses_of_a_changed_boundary(cap, -12.0);
        assert_eq!(losses.len(), 1, "{losses:?}");
        assert_eq!(
            losses[0].code.local_code(),
            "feature.face-recipe-own-name-assumed"
        );
        assert!(losses[0].message.contains(text), "{losses:?}");
    }
}

#[test]
fn a_kept_face_of_several_named_faces_is_an_assumption() {
    for (other, cap) in [(-8.0, 30.0), (-8.0, -8.0), (-5.0, 30.0)] {
        let named = [(99, other), (100, -8.0)];
        let (face, slots, losses) = run_named_configured(&named, cap, |operand, _| {
            operand.resolved_active_face = Some(crate::ids::brep_face_id(100));
        });
        assert_eq!(face.face, Some((6, 100)));
        assert_eq!(slots, [100]);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.face-recipe-own-name-assumed"
        );
    }
}

#[test]
fn the_loss_names_the_face_that_a_stored_cap_prefers() {
    let (face, slots, losses) = run_named_configured(&[(100, -8.0)], -12.0, |_, before| {
        let plane = before
            .surface_planes
            .iter_mut()
            .find(|plane| plane.surface == 10101)
            .unwrap();
        plane.origin = Point3::new(0.0, 0.0, -12.0);
        plane.normal = Vector3::new(0.0, 0.0, 1.0);
    });
    assert_eq!(face.face, Some((6, 100)));
    assert_eq!(slots, [100]);
    assert_eq!(losses.len(), 1);
    assert!(losses[0]
        .message
        .contains("a stored cap agrees with face 101"));
}

#[test]
fn the_named_face_wins_over_a_cap_of_another_face() {
    let (face, slots, losses) = run_named(&[(100, -8.0)], 30.0);
    assert_eq!(face.face, Some((6, 100)));
    assert_eq!(slots, [100]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.face-recipe-own-name-assumed"
    );
}

#[test]
fn a_stored_cap_selects_one_of_several_named_faces() {
    let (face, slots, losses) = run_named(&[(99, -5.0), (100, -8.0)], -8.0);
    assert_eq!(face.face, Some((6, 100)));
    assert_eq!(slots, [100]);
    assert!(losses.is_empty());
}

/// The first operand names face 100 at -8, which two nodes bind, and face 101
/// at -5, which one of these nodes binds.
fn name_two_faces(operand: &mut DesignFaceOperand, before: &mut AsmHistoricalTopology) {
    let bounded = crate::test_support::history::tetrahedron_topology();
    before.face_loops = bounded.face_loops;
    before.loop_coedges = bounded.loop_coedges;
    before.coedge_topology = bounded.coedge_topology;
    before.edge_vertices = bounded.edge_vertices;
    operand.recipe_references[0]
        .candidate_faces
        .push(crate::ids::brep_face_id(101));
    operand.recipe_references[2].candidate_faces.clear();
    let plane = before
        .surface_planes
        .iter_mut()
        .find(|plane| plane.surface == 10101)
        .unwrap();
    plane.origin = Point3::new(0.0, 0.0, -5.0);
    plane.normal = Vector3::new(0.0, 0.0, 1.0);
}

#[test]
fn the_named_face_that_agrees_with_more_nodes_is_the_assumed_target() {
    let (face, slots, losses) = run_named_configured(&[(100, -8.0)], 30.0, name_two_faces);
    assert_eq!(face.face, Some((6, 100)));
    assert_eq!(slots, [100]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.face-recipe-own-name-assumed"
    );
}

#[test]
fn a_stored_cap_of_a_named_face_wins_over_the_face_that_agrees_with_more_nodes() {
    let (face, slots, losses) = run_named_configured(&[(100, -8.0)], -5.0, |operand, before| {
        name_two_faces(operand, before);
        operand.resolved_active_face = Some(crate::ids::brep_face_id(100));
    });
    assert_eq!(face.face, Some((6, 101)));
    assert_eq!(slots, [101]);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("in place of face 100"));
}

#[test]
fn equally_named_faces_select_a_target_in_one_plane() {
    let (face, slots, losses) = run_named(&[(99, -8.0), (100, -8.0)], 30.0);
    assert_eq!(face.face, Some((6, 99)));
    assert_eq!(slots, [99]);
    assert_eq!(losses.len(), 1);
}

/// Two faces of one name in different planes, neither of which a cap or a
/// recipe node selects.
const APART: [(i64, f64); 2] = [(99, -5.0), (100, -8.0)];

#[track_caller]
fn assert_candidate_assumed(losses: &[LossNote], selection: &str) {
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code.local_code(),
        "feature.extrude-target-candidate-assumed"
    );
    for text in [selection, "names faces {99, 100}"] {
        assert!(losses[0].message.contains(text), "{losses:?}");
    }
}

#[test]
fn equally_named_faces_in_different_planes_keep_the_capped_candidate() {
    let (face, slots, losses) = run_named(&APART, 30.0);
    assert_eq!(face.face, Some((6, 3465)));
    assert_eq!(slots, [3465]);
    assert_candidate_assumed(&losses, "preceding face 3465");

    let (face, slots, losses) = run_named_configured(&APART, 30.0, |operand, _| {
        operand.resolved_active_face = None;
    });
    assert_eq!(face.face, Some((6, 3465)));
    assert_eq!(slots, [3465]);
    assert_candidate_assumed(&losses, "preceding face 3465");
}

#[test]
fn equally_named_faces_in_different_planes_keep_a_capped_face_of_the_recipe() {
    let (face, slots, losses) = run_named_configured(&APART, -12.0, |_, before| {
        let plane = plane_of(before, 101);
        plane.origin = Point3::new(0.0, 0.0, -12.0);
        plane.normal = Vector3::new(0.0, 0.0, 1.0);
    });
    assert_eq!(face.face, Some((6, 101)));
    assert_eq!(slots, [101]);
    assert_candidate_assumed(&losses, "preceding face 101");
}

#[test]
fn equally_named_faces_in_different_planes_keep_a_derived_face_of_the_recipe() {
    let (target, slots, losses) = run_steps(
        false,
        (20.0, Some(30.0)),
        false,
        |extrusion, operand, before| {
            name_faces(&APART, extrusion, operand, before);
            // A plane along the travel cannot end it.
            plane_of(before, 101).normal = Vector3::new(0.6, 0.0, 0.8);
            operand.resolved_active_face = Some(crate::ids::brep_face_id(101));
        },
    );
    assert!(target.is_none());
    assert!(slots.is_empty());
    assert_candidate_assumed(&losses, "preceding faces {101}");
}

#[test]
fn equally_named_faces_in_different_planes_without_a_capped_candidate_are_disputed() {
    let (face, slots, losses) = run_named_configured(&APART, 30.0, |_, before| {
        plane_of(before, 3465).origin = Point3::new(0.0, 0.0, 17.0);
    });
    assert_unresolved_target(&face, &slots, &losses);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.extrude-target-disputed"
    );
}

#[test]
fn an_unselected_target_without_a_preceding_candidate_has_no_withdrawal_loss() {
    let (face, slots, losses) = run_configured(false, 17.0, None, |_, operand, _| {
        operand.preceding_candidate_faces.clear();
        operand.candidate_faces.clear();
        operand.unreferenced_candidate_faces.clear();
        operand.resolved_active_face = None;
    });
    assert_eq!(face.face, None);
    assert!(slots.is_empty());
    assert!(losses.is_empty());
}

#[test]
fn a_target_cap_from_an_earlier_link_of_the_state_chain_selects_the_recipe_face() {
    let (travel, sketch, mut scope, group, mut operand) = fixture();
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(6);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 3465, 0.0);
    add_plane(&mut before, 3484, 20.0);
    let mut middle = before.clone();
    add_plane(&mut middle, 394, 18.5);
    let mut after = middle.clone();
    add_plane(&mut after, 395, 7.5);
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![state(22, after), state(14, middle), state(6, before)],
    );
    let last = history
        .states()
        .iter()
        .find(|state| state.state_id == 22)
        .and_then(|state| state.transition.as_ref())
        .unwrap();
    assert_eq!(last.previous_state_id, Some(14));
    assert!(!last.topology.faces.inserted.contains(&394));
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let extrusion = extrusion(&scope, profile, travel);
    let (mut targets, losses) = bind(
        std::slice::from_ref(&extrusion),
        &[sketch],
        &HashMap::new(),
        &mut Inputs {
            places: &HashMap::new(),
            groups: &[group],
            operands: std::slice::from_mut(&mut operand),
            own_names: &mut Vec::new(),
            histories: &[history],
            scope_histories: &HashMap::new(),
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
        },
    )
    .unwrap();
    let face = targets.remove(&scope.id).unwrap();
    assert_eq!(face.face, Some((6, 3484)));
    assert_eq!(operand.resolved_face_slots, [3484]);
    assert!(losses.is_empty());
}
