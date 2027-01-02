// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::history::face_operand_history::{
    bind_historical_face_operand_candidates, FaceOperandTransition,
};
use crate::history::fallback_face::Withdrawals;
use crate::test_support::extrusion::{extrusion, travel};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense,
    HeldTopologies,
};
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::ids::SketchId;

mod across_travel;

const LINEAR_TOLERANCE: f64 = 1.0e-8;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

const GROUP: &str = "f3d:test:group#1448";

fn to_face(offset: f64) -> TravelSides {
    TravelSides::One(TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    })
}

pub(super) fn fixture() -> (
    ExtrudeTravel,
    Sketch,
    DesignParameterScope,
    DesignConstructionOperandGroup,
    DesignFaceOperand,
) {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:test:scope#1424",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        1424,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(22);
        })
        .unwrap();
    let group: DesignConstructionOperandGroup =
        json::from_value(crate::test_support::history::operand_group_with(
            "f3d:test:group#1448",
            1424,
            &[1451],
            &cadmpeg_core::json!({
                "record_index": 1448,
                "class_tag": "338",
                "role": 0x0000_0011_0000_0000_u64,
                "extrude_role": "faces",
                "extrude_face_role": "termination",
                "paired_class_tag": "261",
                "paired_byte_offset": 0,
            }),
        ))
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
        candidate_faces: vec![cadmpeg_f3d_native::ids::brep_face_id(3484)],
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }];
    operand.candidate_faces = vec![
        cadmpeg_f3d_native::ids::brep_face_id(3465),
        cadmpeg_f3d_native::ids::brep_face_id(3484),
    ];
    operand.preceding_candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(3465)];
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
    let (target, slots, losses) = run_steps(ambiguous, (cap, terminal_cap), None, configure);
    (target.unwrap(), slots, losses)
}

/// `history_binding` binds the operand by its recipe first, and gives which
/// names select its face.
fn run_steps(
    ambiguous: bool,
    (cap, terminal_cap): (f64, Option<f64>),
    history_binding: Option<FaceNames>,
    configure: impl FnOnce(&mut Extrusion<'_>, &mut DesignFaceOperand, &mut AsmHistoricalTopology),
) -> (Option<Target>, Vec<i64>, Vec<LossNote>) {
    let (travel, sketch, scope, group, mut operand) = fixture();
    operand.resolved_active_face = Some(cadmpeg_f3d_native::ids::brep_face_id(3465));
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut extrusion = extrusion(&scope, profile, travel);
    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 3465, 0.0);
    add_plane(&mut before, 3484, 20.0);
    if ambiguous {
        add_plane(&mut before, 3486, 20.0);
        operand.recipe_references[0]
            .candidate_faces
            .push(cadmpeg_f3d_native::ids::brep_face_id(3486));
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
    if let Some(names) = history_binding {
        let [current, previous] = histories[0].states() else {
            panic!("expected two states")
        };
        let topology = histories[0].topology(previous).unwrap();
        let state_index =
            crate::history::state_index::StateIndex::new(std::sync::Arc::clone(&topology));
        bind_historical_face_operand_candidates(
            &mut operand,
            &FaceOperandTransition {
                scope: &scope,
                history: &histories[0],
                state: current,
                previous,
                topology: state_index.topology(),
                held: &HeldTopologies::new(&histories),
            },
            &groups,
            &FastMap::default(),
            &state_index,
            &mut crate::history::topology_cache::TopologyQueryCache::default(),
            &mut withdrawals,
        )
        .unwrap();
        for own in &mut withdrawals.own_names {
            own.names = names;
        }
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
            scope_histories: &ScopeHistories::default(),
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            state_indexes: &crate::history::state_index::StateIndexStore::default(),
        },
    )
    .unwrap();
    losses.extend(OwnNameFace::charge(
        &own_names,
        std::slice::from_ref(&operand),
    ));
    assert!(target_losses.iter().all(|loss| loss.is_about(&operand.id)));
    losses.extend(target_losses);
    let face = targets.remove(&scope.id);
    (face, operand.resolved_face_slots, losses)
}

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

/// f3d.md §3.1: a one-sided Extrude travels to a parallel target plane for both
/// values of the direction reversal, also to one behind its start plane.
#[test]
fn a_target_behind_the_start_plane_is_selected_against_the_stored_reversal() {
    let (face, slots, losses) = run_configured(false, -20.0, None, |extrusion, _, before| {
        extrusion.travel.start = TravelStart::ProfilePlane;
        extrusion.travel.sides = to_face(0.0);
        before
            .surface_planes
            .iter_mut()
            .find(|plane| plane.surface == 13484)
            .unwrap()
            .origin = Point3::new(0.0, 0.0, -20.0);
    });
    assert_eq!(face.face, Some((6, 3484)));
    assert_eq!(slots, [3484]);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_one_sided_travel_with_two_targets_ahead_takes_no_target_behind() {
    let (mut travel, ..) = fixture();
    travel.sides = to_face(0.0);
    let mut before = AsmHistoricalTopology::default();
    let caps = [(10, 20.0), (11, 30.0), (12, -20.0)].map(|(face, height)| {
        add_plane(&mut before, face, height);
        AsmHistoricalPlane {
            surface: face,
            origin: Point3::new(0.0, 0.0, height),
            normal: Vector3::new(0.0, 0.0, 1.0),
        }
    });
    let target = |faces: &[i64]| {
        target_ahead(
            &faces.iter().copied().collect(),
            (
                (&before, &FacePlanes::new(&before)),
                &caps.each_ref(),
                0.0,
                (LINEAR_TOLERANCE, ANGULAR_TOLERANCE),
            ),
            (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
            &travel,
        )
    };

    assert_eq!(target(&[10, 11, 12]), None);
    assert_eq!(target(&[10, 12]), Some(10));
    assert_eq!(target(&[12]), Some(12));
}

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
                    (&before, &FacePlanes::new(&before)),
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

fn losses_of_a_changed_boundary(cap: f64, beside: f64, names: FaceNames) -> Vec<LossNote> {
    let (target, slots, losses) = run_steps(
        false,
        (20.0, Some(cap)),
        Some(names),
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
    for names in [FaceNames::FirstOperand, FaceNames::EarlierFeatures] {
        let losses = losses_of_a_changed_boundary(-8.0, 4.0, names);
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn a_face_that_a_cap_contradicts_keeps_the_loss_of_the_names_that_select_it() {
    for (names, code) in [
        (
            FaceNames::FirstOperand,
            crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed,
        ),
        (
            FaceNames::EarlierFeatures,
            crate::loss::F3dLossCode::FeatureFaceRecipePriorFeatureAssumed,
        ),
    ] {
        let losses = losses_of_a_changed_boundary(5.0, 4.0, names);
        assert_eq!(crate::test_support::loss_codes(&losses), [code.kind()]);
    }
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
            scope_histories: &ScopeHistories::default(),
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            state_indexes: &crate::history::state_index::StateIndexStore::default(),
        },
    )
    .unwrap();
    let face = targets.remove(&scope.id).unwrap();
    assert_eq!(face.face, Some((6, 3484)));
    assert_eq!(operand.resolved_face_slots, [3484]);
    assert!(losses.is_empty());
}

fn plane_of(topology: &mut AsmHistoricalTopology, face: i64) -> &mut AsmHistoricalPlane {
    topology
        .surface_planes
        .iter_mut()
        .find(|plane| plane.surface == face + 10000)
        .unwrap()
}

#[test]
fn share_plane_rejects_planes_tilted_beyond_angular_tolerance() {
    let angle = 1.0e-5_f64;
    let mut topology = AsmHistoricalTopology::default();
    for (face, normal) in [
        (1, Vector3::new(0.0, 0.0, 1.0)),
        (2, Vector3::new(angle.sin(), 0.0, angle.cos())),
    ] {
        topology.faces.push(face);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: face + 100,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface: face + 100,
            origin: Point3::new(0.0, 0.0, 0.0),
            normal,
        });
    }
    assert!(!share_plane(&[1, 2], &topology, (1.0e-8, 1.0e-10)));
}
