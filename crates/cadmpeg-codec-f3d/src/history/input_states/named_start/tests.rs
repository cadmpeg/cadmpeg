// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::history::binding_histories::{bind_tail_history_sweep, TailHistoryInputs};
use crate::history::input_states::direct_hole_start_face;
use crate::history::input_states::tests::hole_scope;
use crate::test_support::history::{
    bounded_face_member, face_name_tag, history, linked_state, recipe_operand_reference,
};
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalFaceSample, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistory, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::feature::hole::StartFaceEvidence;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};

const HISTORY: &str = "f3d:one:history#0";

const POINT_DATA: u32 = 110;

const SELECTION: u32 = POINT_DATA + 3;

/// The faces of body 1 and of body 2, each a slot and the height of its plane.
/// Every face has the outward normal -z.
const FACES: [(i64, &[(i64, f64)]); 2] = [(1, &[(3, 8.0), (4, 8.0), (6, 5.0)]), (2, &[(9, 8.0)])];

/// The state before the Hole, in which the faces `named` repeat the names of
/// the selection in full and face 4 repeats a part of them.
fn before(named: &[i64]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    for (body, faces) in FACES {
        let (region, shell) = (body + 100, body + 200);
        let row = |owner_ref, member_refs| AsmHistoricalRelation {
            owner_ref,
            member_refs,
        };
        topology.bodies.push(body);
        topology.regions.push(region);
        topology.shells.push(shell);
        topology.body_regions.push(row(body, vec![region]));
        topology.region_shells.push(row(region, vec![shell]));
        let slots = faces.iter().map(|(face, _)| *face).collect();
        topology.shell_faces.push(row(shell, slots));
        for &(face, height) in faces {
            let plane = PlaneSurface::try_new(
                Point3::new(0.0, 0.0, height),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap();
            topology.faces.push(face);
            topology.face_samples.push(AsmHistoricalFaceSample {
                face,
                surface: HistoricalFaceSurface::Plane(plane),
                reversed: true,
            });
            if named.contains(&face) {
                let tag = face_name_tag(face, "2", &[7, 9]);
                topology.persistent_subentity_tags.push(tag);
            } else if face == 4 {
                let tag = face_name_tag(face, "2", &[7]);
                topology.persistent_subentity_tags.push(tag);
            }
        }
    }
    topology
}

/// A Hole step that updates face 6 of body 1 alone.
fn step(before: &AsmHistoricalTopology) -> AsmHistory {
    let state = |id, previous, updated| {
        let (mut state, _, _) = linked_state(id, previous);
        state.parent = HISTORY.to_owned();
        state.id = format!("{HISTORY}:state#{id}");
        let versions = [(3, 30), (4, 40), (6, updated), (9, 90)]
            .map(|(entity_ref, record_ref)| AsmEntityVersion {
                entity_ref,
                record_ref,
            })
            .to_vec();
        (state, Some(before.clone()), versions)
    };
    let states = vec![state(5, Some(4), 61), state(4, None, 60)];
    history(HISTORY.to_owned(), 0, None, false, states)
}

fn direct_operand(record: u32, ordinal: u32, scope: u32) -> DesignFaceOperand {
    let mut operand = bounded_face_member(100, record, ordinal);
    operand.group = None;
    operand.scope_record_index = scope;
    operand
}

/// The start of a Hole at the height of the faces 3, 4, and 9. Its first direct
/// operand is a point-data record without names, and its second the selection
/// that the record names, with the names 7 and 9 and the resolved faces
/// `resolved`.
fn start(named: &[i64], resolved: &[i64]) -> Option<(u32, i64, StartFaceEvidence)> {
    let mut scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    scope.hole_construction_mut().unwrap().face_selection = None;
    let point_data = direct_operand(POINT_DATA, 0, scope.record_index);
    let mut selection = direct_operand(SELECTION, 1, scope.record_index);
    assert_eq!(point_data.recipe_record_index(), SELECTION);
    let mut prefix = vec![0; 10];
    for word in [1_u32, 3, 1] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    selection.recipe_prefix_bytes = prefix.into();
    selection.recipe_references = [7, 9]
        .map(|reference| recipe_operand_reference(1, "2", reference, &[]))
        .to_vec();
    selection.resolved_face_slots = resolved.to_vec();
    let mut scopes = [scope];
    let mut operands = [point_data, selection];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_tail_history_sweep(
            ctx,
            TailHistoryInputs {
                trim_operations: &mut [],
                scopes: &mut scopes,
                face_operands: &mut operands,
                groups: &[],
                edge_operands: &[],
                edge_identities: &[],
                entity_operands: &[],
                histories: &[step(&before(named))],
                scope_histories: &ScopeHistories::default(),
            },
        )
        .unwrap()
    });
    assert!(losses.is_empty());
    direct_hole_start_face(&scopes[0], &operands)
}

/// f3d.md: the selection of the point-data record names the start face.
#[test]
fn a_hole_starts_on_the_face_that_the_selection_of_its_point_data_record_resolves_to() {
    assert_eq!(
        start(&[], &[9]),
        Some((POINT_DATA, 9, StartFaceEvidence::Stated))
    );
    assert_eq!(start(&[3], &[9]), start(&[], &[9]));
}

/// f3d.md: a selection can resolve to the faces of several bodies that repeat
/// its names. The start face is then the one on a body that the Hole changes.
#[test]
fn a_selection_of_faces_on_several_bodies_starts_the_hole_on_a_changed_body() {
    let named = Some((POINT_DATA, 3, StartFaceEvidence::Named));
    assert_eq!(start(&[3, 9], &[3, 9]), named);
    assert_eq!(start(&[3, 4, 9], &[3, 9]), named);
    assert_eq!(start(&[3, 4], &[3, 4]), None);
    assert_eq!(start(&[3], &[4, 9]), None);
}

/// f3d.md: of several named faces, the start face is the one on a body that the
/// Hole changes.
#[test]
fn the_names_of_the_selection_give_the_start_face_on_a_changed_body() {
    let named = |slot| Some((POINT_DATA, slot, StartFaceEvidence::Named));
    assert_eq!(start(&[3, 9], &[]), named(3));
    assert_eq!(start(&[9], &[]), named(9));
    assert_eq!(start(&[3, 4], &[]), None);
    assert_eq!(start(&[6], &[]), None);
    assert_eq!(start(&[], &[]), None);
}
