// SPDX-License-Identifier: Apache-2.0

use super::{bind, confirm, withdraw, Inputs, LimitFaces, Withdrawn};
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::history::extrude_target::tests::{add_plane, fixture, state};
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{
    authored_timeline, bounded_face_member, changed_boundary_operand, face_name_tag, history_scope,
    operand_group_wire, tetrahedron_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalFaceSample, AsmHistoricalTopology, AsmHistory,
    HistoricalFaceSurface, SharedHistoricalNurbsSurface,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::recipes::{
    DesignComponentBodyContext, DesignComponentNamingSpace,
};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

pub(super) const STREAM: &str = "f3d:Design/BulkStream.dat";
pub(super) const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
pub(super) const OWN: &str = "11111111-1111-1111-1111-111111111111";
pub(super) const TARGET: &str = "22222222-2222-2222-2222-222222222222";
pub(super) const SOURCE_RECORD: u32 = 10;
pub(super) const EXTRUDE_RECORD: u32 = 42;

pub(super) fn history_id(source: &str) -> String {
    format!("f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-history#0")
}

pub(super) fn history(
    source: &str,
    states: Vec<crate::test_support::history::State>,
) -> AsmHistory {
    crate::test_support::history::history(history_id(source), 0, None, false, states)
}

pub(super) fn other_component() -> AsmHistory {
    other_component_with(None)
}

fn other_component_with(twin: Option<f64>) -> AsmHistory {
    other_component_facing(twin, true)
}

/// [`other_component_with`], whose faces look down where `reversed`, and else
/// up.
fn other_component_facing(twin: Option<f64>, reversed: bool) -> AsmHistory {
    let mut topology = tetrahedron_topology();
    topology.faces.clear();
    topology.surfaces.clear();
    let mut samples = Vec::new();
    let named = (0..).zip([0.0, 4.0, 5.0, 6.0]);
    let faces = named.map(|(ordinal, z)| (100 + ordinal, ordinal, z));
    for (face, ordinal, z) in faces.chain(twin.map(|z| (104, 0, z))) {
        add_plane(&mut topology, face, z);
        topology.persistent_subentity_tags.push(face_name_tag(
            face,
            &format!("face{ordinal}"),
            &[ordinal],
        ));
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        samples.push(AsmHistoricalFaceSample {
            face,
            surface: HistoricalFaceSurface::Plane(plane),
            reversed,
        });
    }
    topology.face_samples = samples.into();
    component_with(topology)
}

fn component_with(topology: AsmHistoricalTopology) -> AsmHistory {
    history(
        "a",
        vec![
            state(3, topology),
            state(2, AsmHistoricalTopology::default()),
        ],
    )
}

pub(super) fn own_component(cap: f64) -> AsmHistory {
    own_planes([0.0, cap])
}

/// The Extrude makes two faces, at these heights.
pub(super) fn own_planes([first, second]: [f64; 2]) -> AsmHistory {
    let mut after = AsmHistoricalTopology::default();
    add_plane(&mut after, 500, first);
    add_plane(&mut after, 501, second);
    history(
        "b",
        vec![state(2, after), state(1, AsmHistoricalTopology::default())],
    )
}

pub(super) fn naming_space(record: u64, context: &str, source: &str) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
        id: format!("{STREAM}:component-naming-space#{record}"),
        byte_offset: 0,
        component_record_index: record,
        context_uuid: format!("{record:08}-3333-3333-3333-333333333333")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: Some(DesignComponentBodyContext {
            definition_record_index: record + 1,
            uuid: context.to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: vec![format!("BREP.{source}.smbh")],
        }),
    }
}

pub(super) fn place(context: &str, z: f64) -> LimitPlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[2][3] = z;
    LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![context.to_owned().try_into().unwrap()],
            placement: rows.try_into().unwrap(),
        },
    }
}

pub(super) fn operand() -> DesignFaceOperand {
    let recipe = changed_boundary_operand();
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    for reference in &mut operand.recipe_references {
        reference.candidate_faces.clear();
    }
    operand.resolved_active_face = Some(cadmpeg_f3d_native::ids::brep_face_id(501));
    operand
}

fn run(operand: &mut DesignFaceOperand, (cap, offset): (f64, f64), order: [u32; 2]) -> LimitFaces {
    run_in(
        &[other_component(), own_component(cap)],
        operand,
        offset,
        order,
    )
}

fn run_in(
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_from(OWN, histories, operand, offset, order)
}

fn run_from(
    own: &str,
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_withdrawn(own, histories, operand, (offset, order), &Withdrawn::new())
}

fn run_withdrawn(
    own: &str,
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    (offset, order): (f64, [u32; 2]),
    withdrawn: &Withdrawn,
) -> LimitFaces {
    let source = (source_scope(SOURCE_RECORD, 3), Some("a"));
    let sources = std::slice::from_ref(&source);
    run_scopes(own, sources, histories, operand, (offset, order), withdrawn)
}

pub(super) fn source_scope(record: u32, state: i64) -> DesignParameterScope {
    let id = format!("{STREAM}:scope#{record}");
    let kind = DesignFeatureKind::Extrude;
    history_scope(&id, kind, record, Some(state), Some(state - 1))
}

fn run_after(
    sources: &[(DesignParameterScope, Option<&str>)],
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    let limit = (offset, order);
    run_scopes(OWN, sources, histories, operand, limit, &Withdrawn::new())
}

fn run_scopes(
    own: &str,
    sources: &[(DesignParameterScope, Option<&str>)],
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    (offset, order): (f64, [u32; 2]),
    withdrawn: &Withdrawn,
) -> LimitFaces {
    let end = TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    };
    let travel = travel(DesignExtrudeOperation::NewBody, TravelSides::One(end));
    let limit = (travel, DesignExtrudeFaceRole::Termination);
    run_travel(own, sources, histories, operand, (limit, order), withdrawn)
}

/// [`run_scopes`], where the Extrude runs along `travel` and the group has the
/// role `usage`.
fn run_travel(
    own: &str,
    sources: &[(DesignParameterScope, Option<&str>)],
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    ((travel, usage), order): ((ExtrudeTravel, DesignExtrudeFaceRole), [u32; 2]),
    withdrawn: &Withdrawn,
) -> LimitFaces {
    let sketch = fixture().1;
    let extrude = (source_scope(EXTRUDE_RECORD, 2), Some("b"));
    let bound = || std::iter::once(&extrude).chain(sources);
    let scopes = bound().map(|(scope, _)| scope.clone()).collect::<Vec<_>>();
    let scope_histories = crate::test_support::history::settled_histories(
        bound().filter_map(|(scope, source)| Some((scope.id.clone(), history_id((*source)?)))),
    );
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &[110])).unwrap();
    group.record_index = 100;
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    let extrusion = extrusion(
        &scopes[0],
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone())),
        travel,
    );
    let operands = std::slice::from_mut(operand);
    let extrusions = std::slice::from_ref(&extrusion);
    let places = HashMap::from([(
        GROUP.to_owned(),
        LimitPlaces {
            own: place(own, 1.0),
            target: place(TARGET, 1.7),
            confirmed: None,
        },
    )]);
    let timelines = [authored_timeline(STREAM, &order.map(u64::from))];
    let inputs = Inputs {
        sketches: &[sketch],
        groups: &[group],
        places: &places,
        withdrawn,
        naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
        scopes: &scopes,
        order: crate::design::test_support::order_of(&timelines),
        histories,
        scope_histories: &scope_histories,
        linear_tolerance: 1.0e-8,
        angular_tolerance: 1.0e-9,
    };
    let places = confirm(extrusions, operands, &inputs, &mut Vec::new()).unwrap();
    let inputs = Inputs {
        places: &places,
        ..inputs
    };
    bind(extrusions, operands, &inputs, &mut Vec::new()).unwrap()
}

pub(super) const AUTHORED: [u32; 2] = [SOURCE_RECORD, EXTRUDE_RECORD];

#[test]
fn a_cap_in_the_plane_of_the_named_face_at_its_stored_placement_confirms_it() {
    for ends in [(7.0, 0.0), (9.0, -2.0), (5.0, 2.0)] {
        let mut operand = operand();
        let faces = run(&mut operand, ends, AUTHORED);
        let [(scope, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(*scope, format!("{STREAM}:scope#{EXTRUDE_RECORD}"));
        assert_eq!((face.group_record_index, face.record_index), (100, 110));
        assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
        assert_eq!((face.face.slot, face.face.reversed), (100, true));
        assert_eq!(face.target.keys[0].as_str(), TARGET);
        assert!(!face.by_own_name);
        assert_eq!(operand.resolved_active_face, None);
    }

    for ends in [(9.0, 2.0), (5.0, -2.0), (6.0, 0.0), (17.0, 0.0)] {
        let faces = run(&mut operand(), ends, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.state_id), (100, 3), "{ends:?}");
        assert!(face.by_own_name, "{ends:?}");
    }

    let mut no_prior_state = operand();
    assert!(run(
        &mut no_prior_state,
        (7.0, 0.0),
        [EXTRUDE_RECORD, SOURCE_RECORD]
    )
    .is_empty());
    assert_eq!(no_prior_state.resolved_active_face, None);

    let mut own_history = operand();
    own_history.recipe_references[0].candidate_faces =
        vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
    assert!(run(&mut own_history, (6.5, 0.0), AUTHORED).is_empty());
    assert!(own_history.resolved_active_face.is_some());
}

/// No feature commits to the history of the other component. Its one state with
/// faces is then the state before the Extrude; of two, neither is.
#[test]
fn a_component_that_no_feature_edits_has_its_one_state() {
    let unedited = other_component();
    let topology = unedited.topology(&unedited.states()[0]).unwrap();
    let two_states = history(
        "a",
        vec![state(4, (*topology).clone()), state(3, (*topology).clone())],
    );
    for (component, count) in [(other_component(), 1), (two_states, 0)] {
        let mut operand = operand();
        operand.resolved_active_face = None;
        operand.resolved_face_slots = vec![500];
        let histories = [component, own_component(7.0)];
        let faces = run_after(&[], &histories, &mut operand, 0.0, AUTHORED);
        assert_eq!(faces.len(), count);
        for (_, face) in &faces {
            assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
            assert_eq!((face.face.slot, face.by_own_name), (100, false));
        }
        assert!(operand.resolved_face_slots.is_empty());
    }
}

/// The scope that makes the body of the other component is no timeline item, and
/// no item is known to own it. The recipe can only name a face of the one state
/// with faces, which the scope stores.
#[test]
fn a_scope_without_a_position_makes_the_one_state_of_its_component() {
    let read = |scope: DesignParameterScope| {
        run_created(&[(scope, Some("a"))], [CREATING_ITEM, EXTRUDE_RECORD])
    };
    let faces = read(source_scope(10, 3));
    let [(_, face)] = faces.as_slice() else {
        panic!("one limit face: {faces:?}");
    };
    assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
    assert_eq!((face.face.slot, face.by_own_name), (100, false));
    // The scope stores a state without faces.
    assert!(read(source_scope(10, 2)).is_empty());
    for (no_result, rolled_back) in [(true, false), (false, true)] {
        let mut scope = source_scope(10, 3);
        scope.tail_flags = Some(tail_flags(no_result, rolled_back));
        assert!(read(scope).is_empty());
    }
}

/// The references of the recipe name no face of the history of the Extrude, so
/// a face of that history has its tokens by chance. A start keeps the face.
#[test]
fn a_face_of_the_own_history_that_no_reference_names_is_withdrawn() {
    let termination = DesignExtrudeFaceRole::Termination;
    for (named, usage, slots) in [
        (false, termination, &[][..]),
        (true, termination, &[500]),
        (false, DesignExtrudeFaceRole::Start, &[500]),
    ] {
        let mut operand = operand();
        operand.resolved_active_face = None;
        operand.resolved_face_slots = vec![500];
        if named {
            operand.recipe_references[0].candidate_faces =
                vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
        }
        let mut group: DesignConstructionOperandGroup =
            json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &[110])).unwrap();
        group.record_index = 100;
        group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::Faces,
            usage,
        };
        let places = HashMap::from([(
            GROUP.to_owned(),
            LimitPlaces {
                own: place(OWN, 1.0),
                target: place(TARGET, 1.7),
                confirmed: None,
            },
        )]);
        let withdrawn = withdraw(std::slice::from_mut(&mut operand), &[group], &places);
        assert!(withdrawn.is_empty());
        assert_eq!(operand.resolved_face_slots, slots, "{named}");
    }
}

#[test]
fn only_an_end_cap_tells_two_faces_of_one_name_apart() {
    for twin in [-7.0, 4.0] {
        let histories = [other_component_with(Some(twin)), own_component(7.0)];
        let faces = run_in(&histories, &mut operand(), 0.0, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(face.face.slot, 100, "{twin}");
        assert!(!face.by_own_name);
    }

    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 600, 11.0);
    let mut after = before.clone();
    add_plane(&mut after, 601, 11.0);
    let mut after = state(2, after);
    let updated = after
        .2
        .iter_mut()
        .find(|version| version.entity_ref == 600)
        .unwrap();
    updated.record_ref = 1600;
    let own = history("b", vec![after, state(1, before)]);
    let histories = [other_component_with(Some(4.0)), own];
    let faces = run_in(&histories, &mut operand(), 0.0, AUTHORED);
    assert!(
        faces.iter().all(|(_, face)| face.face.slot != 104),
        "{faces:?}"
    );
    assert!(faces.iter().all(|(_, face)| face.by_own_name));
}

const CREATING_ITEM: u32 = 77;

fn run_created(sources: &[(DesignParameterScope, Option<&str>)], order: [u32; 2]) -> LimitFaces {
    let histories = [other_component(), own_component(7.0)];
    run_after(sources, &histories, &mut operand(), 0.0, order)
}

fn tail_flags(no_result: bool, rolled_back: bool) -> DesignScopeTailFlags {
    DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result,
        rolled_back,
        no_result_offset: 0,
        envelope_offset: None,
    }
}

#[test]
fn equal_faces_of_another_component_end_the_extrude_where_they_share_a_plane() {
    let mut nodeless = operand();
    for reference in &mut nodeless.recipe_references[1..] {
        reference.token = "gone".into();
    }
    let mut uncounted = operand();
    uncounted.recipe_nodes.pop();
    for operand in [nodeless, uncounted] {
        for (twin, cap, face) in [
            (Some(0.0), 7.0, Some((100, true))),
            (Some(0.0), 6.5, Some((100, true))),
            (Some(4.0), 7.0, Some((100, false))),
            (Some(4.0), 11.0, Some((104, false))),
            (Some(4.0), 6.5, None),
            (None, 6.5, Some((100, true))),
        ] {
            let histories = [other_component_with(twin), own_component(cap)];
            let faces = run_in(&histories, &mut operand.clone(), 0.0, AUTHORED);
            let read = faces
                .iter()
                .map(|(_, face)| (face.face.slot, face.by_own_name))
                .collect::<Vec<_>>();
            assert_eq!(read, Vec::from_iter(face), "{twin:?} {cap}");
        }
    }
}

#[test]
fn equal_faces_of_another_component_replace_a_named_copy_where_a_cap_agrees() {
    for (cap, face, own_slots) in [(7.0, Some(100), &[][..]), (6.5, None, &[500])] {
        let mut operand = operand();
        for reference in &mut operand.recipe_references[1..] {
            reference.token = "gone".into();
        }
        operand.recipe_references[0].candidate_faces =
            vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
        operand.resolved_face_slots = vec![500];
        let histories = [other_component_with(Some(0.0)), own_component(cap)];
        let faces = run_in(&histories, &mut operand, 0.0, AUTHORED);
        let read = faces.iter().map(|(_, face)| face.face.slot);
        assert_eq!(read.collect::<Vec<_>>(), Vec::from_iter(face), "{cap}");
        assert_eq!(operand.resolved_face_slots, own_slots, "{cap}");
    }
}

#[test]
fn a_confirmed_end_keeps_a_copy_only_where_the_cap_agrees_with_it() {
    for (height, own_slots) in [(7.0, &[600][..]), (3.0, &[])] {
        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, 600, height);
        let mut after = before.clone();
        add_plane(&mut after, 501, 7.0);
        let own = history("b", vec![state(2, after), state(1, before)]);
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces =
            vec![cadmpeg_f3d_native::ids::brep_face_id(600)];
        operand.resolved_face_slots = vec![600];
        let faces = run_in(&[other_component(), own], &mut operand, 0.0, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.brep_source.as_str(), face.face.slot), ("a.smbh", 100));
        assert_eq!(operand.resolved_face_slots, own_slots, "{height}");
    }
}

#[test]
fn an_end_without_a_selected_face_of_its_own_history_is_in_the_other_component() {
    for (selected, face, by_own_name) in [(None, Some(100), true), (Some(500), None, false)] {
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces = [500, 501]
            .map(cadmpeg_f3d_native::ids::brep_face_id)
            .to_vec();
        operand.resolved_active_face = None;
        operand.resolved_face_slots = Vec::from_iter(selected);
        let histories = [other_component(), own_component(6.5)];
        let faces = run_in(&histories, &mut operand, 0.0, AUTHORED);
        let read = faces
            .iter()
            .map(|(_, face)| (face.brep_source.as_str(), face.face.slot, face.by_own_name));
        let expected = face.map(|slot| ("a.smbh", slot, by_own_name));
        assert_eq!(
            read.collect::<Vec<_>>(),
            Vec::from_iter(expected),
            "{selected:?}"
        );
        assert_eq!(
            operand.resolved_face_slots,
            Vec::from_iter(selected),
            "{selected:?}"
        );
    }
}

#[test]
fn an_end_keeps_its_own_history_where_it_selects_faces_or_a_stored_plane_agrees() {
    let from_face = || TravelStart::Faces {
        group: format!("{GROUP}0"),
        offset: 0.0,
    };
    for (start, height, cap, selected, is_elsewhere) in [
        (TravelStart::ProfilePlane, 3.0, 3.0, &[][..], false),
        (TravelStart::ProfilePlane, 3.0, 5.0, &[], true),
        (TravelStart::ProfilePlane, 0.0, 0.0, &[], true),
        (TravelStart::ProfilePlane, 3.0, 5.0, &[600, 601], false),
        (from_face(), 3.0, 3.0, &[], false),
        (from_face(), 3.0, 5.0, &[], true),
    ] {
        let case = format!("{start:?} {height} {cap} {selected:?}");
        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, 600, height);
        let mut after = before.clone();
        add_plane(&mut after, 501, cap);
        let own = history("b", vec![state(2, after), state(1, before)]);
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces =
            vec![cadmpeg_f3d_native::ids::brep_face_id(600)];
        operand.resolved_active_face = None;
        operand.resolved_face_slots = selected.to_vec();
        let end = TravelEnd::Faces {
            group: GROUP.into(),
            offset: Some(0.0),
        };
        let travel = ExtrudeTravel {
            start,
            ..travel(DesignExtrudeOperation::NewBody, TravelSides::One(end))
        };
        let limit = (travel, DesignExtrudeFaceRole::Termination);
        let source = (source_scope(SOURCE_RECORD, 3), Some("a"));
        let faces = run_travel(
            OWN,
            std::slice::from_ref(&source),
            &[other_component(), own],
            &mut operand,
            (limit, AUTHORED),
            &Withdrawn::new(),
        );
        let read = faces
            .iter()
            .map(|(_, face)| (face.face.slot, face.by_own_name));
        let expected = is_elsewhere.then_some((100, true));
        assert_eq!(read.collect::<Vec<_>>(), Vec::from_iter(expected), "{case}");
        assert_eq!(operand.resolved_face_slots, selected, "{case}");
    }
}

#[test]
fn a_two_sided_extrude_keeps_the_face_that_its_own_history_names() {
    let mut operand = operand();
    operand.recipe_references[0].candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
    operand.resolved_active_face = None;
    operand.resolved_face_slots = vec![500];
    let end = TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(0.0),
    };
    let other = TravelEnd::Distance {
        length: 7.0,
        drafted: false,
    };
    let travel = travel(
        DesignExtrudeOperation::NewBody,
        TravelSides::Two(end, other),
    );
    let limit = (travel, DesignExtrudeFaceRole::Termination);
    let source = (source_scope(SOURCE_RECORD, 3), Some("a"));
    let faces = run_travel(
        OWN,
        std::slice::from_ref(&source),
        &[other_component(), own_component(7.0)],
        &mut operand,
        (limit, AUTHORED),
        &Withdrawn::new(),
    );
    assert!(faces.is_empty());
    assert_eq!(operand.resolved_face_slots, [500]);
}

/// A spline face over the plane at `z`.
fn add_spline(topology: &mut AsmHistoricalTopology, face: i64, z: f64) {
    topology.faces.push(face);
    topology.surfaces.push(face + 10000);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: face + 10000,
    });
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let rows = [0.0, 1.0].map(|x| [0.0, 1.0].map(|y| Point3::new(x, y, z + x * y)).to_vec());
    let lanes = NurbsSurfaceLanes::new(rows.to_vec(), None);
    let surface = NurbsSurface::from_lanes(axis(), axis(), lanes, false).unwrap();
    topology.face_samples.push(AsmHistoricalFaceSample {
        face,
        surface: HistoricalFaceSurface::Nurbs(SharedHistoricalNurbsSurface(std::sync::Arc::new(
            surface,
        ))),
        reversed: false,
    });
}

/// The history of the Extrude holds a face with the names of the target in the
/// place that the target has in its own component, 7 mm from its stored place.
#[test]
fn a_made_face_on_the_spline_surface_of_a_target_confirms_an_end_of_either_side() {
    let end = |offset| TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    };
    let distance = || TravelEnd::Distance {
        length: 3.0,
        drafted: false,
    };
    for (sides, made, earlier, is_elsewhere) in [
        (TravelSides::One(end(0.0)), 7.0, None, true),
        (TravelSides::Two(end(0.0), distance()), 7.0, None, true),
        (TravelSides::Two(distance(), end(0.0)), 7.0, None, true),
        (TravelSides::Two(end(0.0), distance()), 0.0, None, false),
        (TravelSides::Two(end(0.0), distance()), 7.5, None, false),
        (TravelSides::Two(end(1.0), distance()), 7.0, None, false),
        (
            TravelSides::Two(end(0.0), distance()),
            7.0,
            Some(7.0),
            false,
        ),
    ] {
        let case = format!("{sides:?} {made} {earlier:?}");
        let mut target = tetrahedron_topology();
        target.faces.clear();
        target.surfaces.clear();
        add_spline(&mut target, 100, 0.0);
        target
            .persistent_subentity_tags
            .push(face_name_tag(100, "face0", &[0]));
        let mut before = AsmHistoricalTopology::default();
        add_spline(&mut before, 600, 0.0);
        if let Some(z) = earlier {
            add_spline(&mut before, 601, z);
        }
        let mut after = before.clone();
        add_spline(&mut after, 700, made);
        let own = history("b", vec![state(2, after), state(1, before)]);
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces =
            vec![cadmpeg_f3d_native::ids::brep_face_id(600)];
        operand.resolved_active_face = None;
        operand.resolved_face_slots = vec![600];
        let travel = travel(DesignExtrudeOperation::NewBody, sides);
        let source = (source_scope(SOURCE_RECORD, 3), Some("a"));
        let faces = run_travel(
            OWN,
            std::slice::from_ref(&source),
            &[component_with(target), own],
            &mut operand,
            ((travel, DesignExtrudeFaceRole::Termination), AUTHORED),
            &Withdrawn::new(),
        );
        let read = faces
            .iter()
            .map(|(_, face)| (face.brep_source.as_str(), face.face.slot, face.by_own_name));
        let expected = is_elsewhere.then_some(("a.smbh", 100, false));
        assert_eq!(read.collect::<Vec<_>>(), Vec::from_iter(expected), "{case}");
        let kept = if is_elsewhere { Vec::new() } else { vec![600] };
        assert_eq!(operand.resolved_face_slots, kept, "{case}");
    }
}

/// Bind an Extrude that starts `offset` from the face in [`other_component`],
/// which lies at z = 7 in the component of the Extrude and looks down where
/// `down`, and runs 5 mm.
fn run_start(planes: [f64; 2], (offset, down): (f64, bool), reversed: Option<bool>) -> LimitFaces {
    let end = TravelEnd::Distance {
        length: 5.0,
        drafted: false,
    };
    let travel = ExtrudeTravel {
        start: TravelStart::Faces {
            group: GROUP.into(),
            offset,
        },
        reversed,
        ..travel(DesignExtrudeOperation::NewBody, TravelSides::One(end))
    };
    let source = (source_scope(SOURCE_RECORD, 3), Some("a"));
    run_travel(
        OWN,
        std::slice::from_ref(&source),
        &[other_component_facing(None, down), own_planes(planes)],
        &mut operand(),
        ((travel, DesignExtrudeFaceRole::Start), AUTHORED),
        &Withdrawn::new(),
    )
}

#[test]
fn the_two_caps_of_a_distance_confirm_the_face_that_starts_it() {
    let (up, down) = (Some(false), Some(true));
    for (planes, offset, reversed, confirmed) in [
        ([7.0, 12.0], (0.0, true), up, true),
        ([7.0, 2.0], (0.0, true), down, true),
        // The offset runs along the outward normal of the face.
        ([9.0, 14.0], (2.0, false), up, true),
        ([5.0, 10.0], (2.0, false), up, false),
        ([5.0, 10.0], (2.0, true), up, true),
        ([9.0, 14.0], (2.0, true), up, false),
        ([10.0, 5.0], (-2.0, false), up, true),
        // The face lies in the plane of the end, or in the plane of no cap.
        ([2.0, 7.0], (0.0, true), up, false),
        ([7.0, 13.0], (0.0, true), up, false),
        ([8.0, 13.0], (0.0, true), up, false),
        ([7.0, 12.0], (0.0, true), None, false),
    ] {
        let faces = run_start(planes, offset, reversed);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        let case = format!("{planes:?} {offset:?} {reversed:?}");
        assert_eq!((face.face.slot, face.state_id), (100, 3), "{case}");
        assert_eq!(face.by_own_name, !confirmed, "{case}");
    }
}

fn own_body(cap: f64) -> AsmHistory {
    let other = other_component();
    let before = other.topology(&other.states()[0]).unwrap();
    let mut after = (*before).clone();
    add_plane(&mut after, 501, cap);
    history("b", vec![state(2, after), state(1, (*before).clone())])
}

#[test]
fn a_face_in_another_occurrence_is_read_in_the_state_before_the_extrude() {
    for order in [AUTHORED, [EXTRUDE_RECORD, SOURCE_RECORD]] {
        for (cap, by_own_name) in [(7.0, false), (6.5, true)] {
            let mut operand = operand();
            let faces = run_from(TARGET, &[own_body(cap)], &mut operand, 0.0, order);
            let [(_, face)] = faces.as_slice() else {
                panic!("one limit face: {faces:?}");
            };
            assert_eq!((face.brep_source.as_str(), face.state_id), ("b.smbh", 1));
            assert_eq!((face.face.slot, face.by_own_name), (100, by_own_name));
        }
    }

    for (own, cap, own_slots, count) in [
        (TARGET, 7.0, &[][..], 1),
        (OWN, 6.5, &[500], 0),
        (OWN, 7.0, &[], 1),
    ] {
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces =
            vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
        operand.resolved_face_slots = vec![500];
        let faces = run_from(
            own,
            &[other_component(), own_component(cap)],
            &mut operand,
            0.0,
            AUTHORED,
        );
        assert_eq!(faces.len(), count, "{own} {cap}");
        assert!(faces.iter().all(|(_, face)| !face.by_own_name));
        assert_eq!(operand.resolved_face_slots, own_slots, "{own} {cap}");
    }

    let mut missing_state = operand();
    missing_state.resolved_face_slots = vec![500];
    let histories = [other_component(), own_component(7.0)];
    let faces = run_from(
        TARGET,
        &histories,
        &mut missing_state,
        0.0,
        [EXTRUDE_RECORD, SOURCE_RECORD],
    );
    assert!(faces.is_empty() && missing_state.resolved_face_slots.is_empty());

    for (cap, by_own_name) in [(13.0, false), (6.5, true)] {
        let mut operand = operand();
        for reference in &mut operand.recipe_references {
            reference.token = "gone".into();
        }
        let withdrawn = Withdrawn::from([(operand.id.clone(), 103)]);
        let limit = (0.0, AUTHORED);
        let faces = run_withdrawn(TARGET, &[own_body(cap)], &mut operand, limit, &withdrawn);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.by_own_name), (103, by_own_name));
    }
}

#[test]
fn a_group_that_selects_in_another_occurrence_takes_no_target_of_the_own_one() {
    for (own, elsewhere) in [(TARGET, true), (OWN, false)] {
        let (travel, sketch, scope, group, mut operand) = fixture();
        operand.resolved_active_face = Some(cadmpeg_f3d_native::ids::brep_face_id(3465));
        let id = operand.id.clone();
        let places = HashMap::from([(
            group.id.clone(),
            LimitPlaces {
                own: place(own, 1.0),
                target: place(TARGET, 1.7),
                confirmed: None,
            },
        )]);
        let groups = [group];
        let operands = std::slice::from_mut(&mut operand);
        let withdrawn = withdraw(operands, &groups, &places);
        assert_eq!(withdrawn.get(&id), elsewhere.then_some(&3465));
        assert_eq!(operands[0].resolved_active_face.is_none(), elsewhere);

        let mut before = AsmHistoricalTopology::default();
        add_plane(&mut before, 3465, 0.0);
        add_plane(&mut before, 3484, 20.0);
        let mut after = before.clone();
        add_plane(&mut after, 394, 18.5);
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![state(22, after), state(6, before)],
        );
        let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
        let (targets, losses) = crate::history::extrude_target::bind(
            &[extrusion(&scope, profile, travel)],
            &[sketch],
            &HashMap::new(),
            &mut crate::history::extrude_target::Inputs {
                groups: &groups,
                places: &places,
                operands,
                own_names: &mut Vec::new(),
                histories: &[history],
                scope_histories: &ScopeHistories::default(),
                linear_tolerance: 1.0e-8,
                angular_tolerance: 1.0e-9,
            },
        )
        .unwrap();
        assert_eq!(targets.is_empty(), elsewhere);
        assert!(!elsewhere || losses.is_empty(), "{losses:?}");
        let slots: &[i64] = if elsewhere { &[] } else { &[3484] };
        assert_eq!(operand.resolved_face_slots, slots);
    }
}
