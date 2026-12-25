// SPDX-License-Identifier: Apache-2.0
use super::{bind, withdraw, Inputs, LimitFaces, Withdrawn};
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::tests::{add_plane, fixture, state};
use crate::history_records::{
    AsmHistoricalFaceSample, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use crate::records::feature::component_item::DesignComponentItem;
use crate::records::feature::extrude::limit_face::DesignOccurrencePlace;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignScopeTailFlags,
};
use crate::records::identity::Located;
use crate::records::recipes::{DesignComponentBodyContext, DesignComponentNamingSpace};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, face_name_tag, history_scope,
    operand_group_wire, tetrahedron_topology, two_scope_timeline,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
const OWN: &str = "11111111-1111-1111-1111-111111111111";
const TARGET: &str = "22222222-2222-2222-2222-222222222222";
/// The feature of the other component, and the Extrude.
const SOURCE_RECORD: u32 = 10;
const EXTRUDE_RECORD: u32 = 42;

fn history_id(source: &str) -> String {
    format!("f3d:Design/Breps.BlobParts/BREP.{source}.smbh:asm-history#0")
}

fn history(source: &str, states: Vec<crate::test_support::history::State>) -> AsmHistory {
    crate::test_support::history::history(history_id(source), 0, None, false, states)
}

/// The recipe names face 100, in the plane z = 0, and no face boundary holds
/// all of its nodes.
fn other_component() -> AsmHistory {
    other_component_with(None)
}

/// [`other_component`], where a further face 104 in the plane z = `twin` has
/// the name of face 100 also.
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
    history(
        "a",
        vec![
            state(3, topology),
            state(2, AsmHistoricalTopology::default()),
        ],
    )
}

/// The Extrude makes a cap in the plane z = `cap`.
fn own_component(cap: f64) -> AsmHistory {
    own_planes([0.0, cap])
}

/// The Extrude makes two faces, at these heights.
fn own_planes([first, second]: [f64; 2]) -> AsmHistory {
    let mut after = AsmHistoricalTopology::default();
    add_plane(&mut after, 500, first);
    add_plane(&mut after, 501, second);
    history(
        "b",
        vec![state(2, after), state(1, AsmHistoricalTopology::default())],
    )
}

fn naming_space(record: u64, context: &str, source: &str) -> DesignComponentNamingSpace {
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
            uuid: context.to_owned().try_into().unwrap(),
            uuid_offset: 0,
            blob_names: vec![format!("BREP.{source}.smbh")],
        }),
    }
}

/// The component `context`, `z` centimetres above the root component.
fn place(context: &str, z: f64) -> LimitPlace {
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

fn operand() -> DesignFaceOperand {
    let recipe = changed_boundary_operand();
    let mut operand = bounded_face_member(100, 110, 0);
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;
    for reference in &mut operand.recipe_references {
        reference.candidate_faces.clear();
    }
    operand.resolved_active_face = Some(crate::ids::brep_face_id(501));
    operand
}

/// Bind the Extrude to the face in [`other_component`], where its history is
/// [`own_component`].
fn run(operand: &mut DesignFaceOperand, (cap, offset): (f64, f64), order: [u32; 2]) -> LimitFaces {
    run_in(
        &[other_component(), own_component(cap)],
        operand,
        offset,
        order,
    )
}

/// Bind the Extrude, which starts at z = 0 along +Z in a component 1 cm above
/// the root component and ends `offset` from its target, a face of a component
/// 1.7 cm above it.
fn run_in(
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_from(OWN, histories, operand, offset, order)
}

/// [`run_in`], where the first locator names the component `own`.
fn run_from(
    own: &str,
    histories: &[AsmHistory],
    operand: &mut DesignFaceOperand,
    offset: f64,
    order: [u32; 2],
) -> LimitFaces {
    run_withdrawn(own, histories, operand, (offset, order), &Withdrawn::new())
}

/// [`run_from`], where the operand selected the faces `withdrawn` in the
/// occurrence of the Extrude.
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

/// The scope `record`, which leaves its history in the state `state`.
fn source_scope(record: u32, state: i64) -> DesignParameterScope {
    let id = format!("{STREAM}:scope#{record}");
    let kind = DesignFeatureKind::Extrude;
    history_scope(&id, kind, record, Some(state), Some(state - 1))
}

/// [`run_in`], where `sources` are the scopes of the document other than the
/// Extrude, each with the history that it binds.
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

/// [`run_after`], where the first locator names the component `own` and the
/// operand selected the faces `withdrawn` in the occurrence of the Extrude.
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
    let scope_histories = bound()
        .filter_map(|(scope, source)| Some((scope.id.clone(), history_id((*source)?))))
        .collect::<HashMap<_, _>>();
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
    bind(
        std::slice::from_ref(&extrusion),
        std::slice::from_mut(operand),
        &Inputs {
            sketches: &[sketch],
            groups: &[group],
            places: &HashMap::from([(
                GROUP.to_owned(),
                LimitPlaces {
                    own: place(own, 1.0),
                    target: place(TARGET, 1.7),
                },
            )]),
            withdrawn,
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            timelines: &[two_scope_timeline(STREAM, order.map(u64::from))],
            histories,
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
    )
    .unwrap()
}

const AUTHORED: [u32; 2] = [SOURCE_RECORD, EXTRUDE_RECORD];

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
}

/// The outward normal of the face is -Z, and its plane lies at 7.
#[test]
fn a_cap_at_the_offset_against_the_outward_normal_does_not_confirm_the_face() {
    for ends in [(9.0, 2.0), (5.0, -2.0)] {
        let faces = run(&mut operand(), ends, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.by_own_name), (100, true), "{ends:?}");
    }
}

#[test]
fn a_named_face_that_no_cap_confirms_is_selected_by_its_own_name() {
    // 17 is the plane of the face in the root component.
    for cap in [6.0, 17.0] {
        let faces = run(&mut operand(), (cap, 0.0), AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.state_id), (100, 3));
        assert!(face.by_own_name);
    }
}

#[test]
fn a_component_without_a_state_before_the_extrude_gives_no_face() {
    let mut operand = operand();
    let faces = run(&mut operand, (7.0, 0.0), [EXTRUDE_RECORD, SOURCE_RECORD]);
    assert!(faces.is_empty());
    assert_eq!(operand.resolved_active_face, None);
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
            operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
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
            },
        )]);
        let withdrawn = withdraw(std::slice::from_mut(&mut operand), &[group], &places);
        assert!(withdrawn.is_empty());
        assert_eq!(operand.resolved_face_slots, slots, "{named}");
    }
}

#[test]
fn a_recipe_that_names_a_face_of_its_own_history_keeps_its_reading() {
    let mut operand = operand();
    operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
    let faces = run(&mut operand, (7.0, 0.0), AUTHORED);
    assert!(faces.is_empty());
    assert!(operand.resolved_active_face.is_some());
}

/// The recipe names a face in the history of the Extrude. That is the place of
/// the target only where the target lies in no other occurrence.
#[test]
fn a_face_in_another_occurrence_of_the_same_component_takes_the_place_of_that_one() {
    for (own, own_slots, count) in [(TARGET, &[][..], 1), (OWN, &[500], 0)] {
        let mut operand = operand();
        operand.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
        operand.resolved_face_slots = vec![500];
        let faces = run_from(
            own,
            &[other_component(), own_component(7.0)],
            &mut operand,
            0.0,
            AUTHORED,
        );
        assert_eq!(faces.len(), count, "{own}");
        assert!(faces.iter().all(|(_, face)| !face.by_own_name));
        assert_eq!(operand.resolved_face_slots, own_slots, "{own}");
    }
}

/// No state of the component stands before the Extrude.
#[test]
fn a_face_in_another_occurrence_without_a_state_keeps_no_own_reading() {
    let mut operand = operand();
    operand.resolved_face_slots = vec![500];
    let histories = [other_component(), own_component(7.0)];
    let order = [EXTRUDE_RECORD, SOURCE_RECORD];
    let faces = run_from(TARGET, &histories, &mut operand, 0.0, order);
    assert!(faces.is_empty() && operand.resolved_face_slots.is_empty());
}

/// The target is face 100, 7 mm above the start. Face 104 has the same name.
#[test]
fn only_an_end_cap_tells_two_faces_of_one_name_apart() {
    // The start plane, and a plane beyond the target.
    for twin in [-7.0, 4.0] {
        let histories = [other_component_with(Some(twin)), own_component(7.0)];
        let faces = run_in(&histories, &mut operand(), 0.0, AUTHORED);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!(face.face.slot, 100, "{twin}");
        assert!(!face.by_own_name);
    }
}

/// The Extrude cuts the body between the planes z = 0 and z = 11, updates its
/// upper face and leaves no end cap. Face 104 touches the upper face.
#[test]
fn an_updated_face_of_the_cut_body_confirms_no_target() {
    let mut before = AsmHistoricalTopology::default();
    add_plane(&mut before, 600, 11.0);
    let mut after = before.clone();
    // A piece that the cut splits off the updated face.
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

/// The timeline item that creates the other component. It has no scope.
const CREATING_ITEM: u32 = 77;

/// [`source_scope`] of the component that [`CREATING_ITEM`] creates. It is no
/// timeline item.
fn created_scope(record: u32, state: i64) -> DesignParameterScope {
    let mut scope = source_scope(record, state);
    scope.component_item = Some(DesignComponentItem {
        item: Located {
            value: CREATING_ITEM,
            offset: 0,
        },
        collection: Located {
            value: 78,
            offset: 0,
        },
    });
    scope
}

fn run_created(sources: &[(DesignParameterScope, Option<&str>)], order: [u32; 2]) -> LimitFaces {
    let histories = [other_component(), own_component(7.0)];
    run_after(sources, &histories, &mut operand(), 0.0, order)
}

#[test]
fn the_scopes_of_a_created_component_stand_at_the_item_that_creates_it() {
    let first = (created_scope(10, 2), Some("a"));
    let last = (created_scope(11, 3), Some("a"));
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    for sources in [vec![first.clone(), last.clone()], vec![last.clone(), first]] {
        let faces = run_created(&sources, created);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.state_id), (100, 3));
        assert!(!face.by_own_name);
    }
    let late = [EXTRUDE_RECORD, CREATING_ITEM];
    assert!(run_created(std::slice::from_ref(&last), late).is_empty());
}

/// Both histories store the state 2.
#[test]
fn a_scope_without_a_binding_takes_the_history_of_its_component() {
    let known = (created_scope(10, 3), Some("a"));
    let open = (created_scope(11, 2), None);
    let mut other = open.clone();
    other.0.component_item.as_mut().unwrap().collection.value = 79;
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    let read = |sources: Vec<_>| run_created(&sources, created).len();
    assert_eq!(read(vec![known.clone(), open.clone()]), 1);
    assert_eq!(read(vec![open, known.clone()]), 1);
    // The history of another component is not known.
    assert_eq!(read(vec![known.clone(), other.clone()]), 0);
    assert_eq!(read(vec![other, known.clone()]), 0);
    // A scope that keeps the state of its history leaves the reading as it is.
    let mut sketch = created_scope(12, 2);
    sketch
        .try_edit(|draft| draft.previous_history_state_id = Some(2))
        .unwrap();
    sketch.component_item = known.0.component_item;
    assert_eq!(read(vec![known, (sketch, None)]), 1);
}

#[test]
fn a_scope_of_a_created_component_without_a_state_leaves_the_state_open() {
    let known = (created_scope(10, 3), Some("a"));
    let mut stateless = source_scope(11, 3);
    stateless
        .try_edit(|draft| draft.history_state_id = None)
        .unwrap();
    stateless.component_item = known.0.component_item;
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    for sources in [
        vec![known.clone(), (stateless.clone(), None)],
        vec![(stateless, None), known],
    ] {
        assert!(run_created(&sources, created).is_empty());
    }
}

/// The history of the component holds the states 2 and 3.
#[test]
fn a_scope_of_a_created_component_with_an_unknown_state_leaves_the_state_open() {
    let known = (created_scope(10, 3), Some("a"));
    let unknown = (created_scope(11, 5), None);
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    for sources in [vec![known.clone(), unknown.clone()], vec![unknown, known]] {
        assert!(run_created(&sources, created).is_empty());
    }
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
fn a_scope_of_a_created_component_without_a_current_result_leaves_the_state_open() {
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    for (no_result, rolled_back) in [(false, false), (true, false), (false, true)] {
        let mut scope = created_scope(10, 3);
        scope.tail_flags = Some(tail_flags(no_result, rolled_back));
        let sources = vec![(scope, Some("a"))];
        let holds = !no_result && !rolled_back;
        assert_eq!(run_created(&sources, created).len(), usize::from(holds));
    }
}

#[test]
fn a_scope_whose_creating_item_is_not_read_leaves_its_history_open() {
    let known = (created_scope(10, 3), Some("a"));
    let mut unread = source_scope(11, 3);
    unread.component_unread = true;
    let created = [CREATING_ITEM, EXTRUDE_RECORD];
    let read = |sources: Vec<_>| run_created(&sources, created).len();
    assert_eq!(read(vec![known.clone(), (unread.clone(), Some("a"))]), 0);
    assert_eq!(read(vec![known, (unread, Some("b"))]), 1);
}

/// The timeline lists the Extrude before the item that links the scope.
#[test]
fn a_linked_scope_stands_at_the_item_that_links_it() {
    const LINKING: u32 = 90;
    for scope in [created_scope, source_scope] {
        let linked = scope(10, 3);
        let mut linking = source_scope(LINKING, 2);
        linking.linked_scopes = vec![10];
        let sources = vec![(linked, Some("a")), (linking, Some("b"))];
        assert!(run_created(&sources, [EXTRUDE_RECORD, LINKING]).is_empty());
        assert_eq!(run_created(&sources, [LINKING, EXTRUDE_RECORD]).len(), 1);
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

/// The timeline item that links the scopes of [`run_repeated`].
const REPEATED_ITEM: u32 = 90;

/// Bind the Extrude after an item that changes the history "b" and links
/// `linked`, which repeat its operation in the history "a", in this order.
fn run_repeated(linked: &[DesignParameterScope]) -> LimitFaces {
    let mut item = source_scope(REPEATED_ITEM, 2);
    item.linked_scopes = linked.iter().map(|scope| scope.record_index).collect();
    let mut sources = vec![(item, Some("b"))];
    sources.extend(linked.iter().map(|scope| (scope.clone(), Some("a"))));
    run_created(&sources, [REPEATED_ITEM, EXTRUDE_RECORD])
}

/// The states of the linked scopes stand in the reverse of the record order.
#[test]
fn the_highest_state_of_the_scopes_that_repeat_an_item_is_the_state_after_it() {
    let (last, first) = (source_scope(10, 3), source_scope(11, 2));
    for linked in [[last.clone(), first.clone()], [first, last]] {
        let faces = run_repeated(&linked);
        let [(_, face)] = faces.as_slice() else {
            panic!("one limit face: {faces:?}");
        };
        assert_eq!((face.face.slot, face.state_id), (100, 3));
    }
}

#[test]
fn a_scope_that_repeats_an_item_without_a_current_result_leaves_the_state_open() {
    for (no_result, rolled_back) in [(false, false), (true, false), (false, true)] {
        let holds = usize::from(!no_result && !rolled_back);
        let mut alone = source_scope(10, 3);
        alone.tail_flags = Some(tail_flags(no_result, rolled_back));
        assert_eq!(run_repeated(&[alone]).len(), holds);
        let known = source_scope(10, 3);
        let mut other = source_scope(11, 2);
        other.tail_flags = Some(tail_flags(no_result, rolled_back));
        for linked in [[known.clone(), other.clone()], [other, known]] {
            assert_eq!(run_repeated(&linked).len(), holds);
        }
    }
}

/// The history "a" holds the states 2 and 3.
#[test]
fn a_scope_that_repeats_an_item_with_an_unknown_state_leaves_the_state_open() {
    let (known, unknown) = (source_scope(10, 3), source_scope(11, 5));
    for linked in [[known.clone(), unknown.clone()], [unknown, known]] {
        assert!(run_repeated(&linked).is_empty());
    }
}

/// The item links the Extrude also, so no scope of the item stands before it.
#[test]
fn an_extrude_that_repeats_an_item_is_read_in_the_state_before_the_item() {
    let mut item = source_scope(REPEATED_ITEM, 2);
    item.linked_scopes = vec![11, EXTRUDE_RECORD];
    let sources = [
        (source_scope(10, 3), Some("a")),
        (item, Some("b")),
        (source_scope(11, 2), Some("a")),
    ];
    let faces = run_created(&sources, [10, REPEATED_ITEM]);
    let [(_, face)] = faces.as_slice() else {
        panic!("one limit face: {faces:?}");
    };
    assert_eq!((face.face.slot, face.state_id), (100, 3));
}

/// The link GUID joins the scopes of one Reverse Normal item.
#[test]
fn a_linked_reverse_normal_scope_without_a_current_result_leaves_the_state_open() {
    let link = "44444444-4444-4444-4444-444444444444";
    let reversed = |record: u32, state: i64| {
        let id = format!("{STREAM}:scope#{record}");
        let kind = DesignFeatureKind::ReverseNormal;
        let mut scope = history_scope(&id, kind, record, Some(state), Some(state - 1));
        let stored = crate::test_support::reverse_normal::linked(record, Some(link));
        if let DesignScopePayloadMut::ReverseNormal(slot) = scope.payload_mut() {
            *slot = stored.reverse_normal_operation().cloned();
        }
        scope
    };
    for no_result in [false, true] {
        let mut linked = reversed(10, 3);
        linked.tail_flags = Some(tail_flags(no_result, false));
        let sources = [(reversed(9, 2), Some("b")), (linked, Some("a"))];
        let faces = run_created(&sources, [9, EXTRUDE_RECORD]);
        assert_eq!(faces.len(), usize::from(!no_result));
    }
}

/// The history of the Extrude, which holds the faces of [`other_component`] in
/// the state before it and makes a cap in the plane z = `cap`.
fn own_body(cap: f64) -> AsmHistory {
    let other = other_component();
    let before = other.topology(&other.states()[0]).unwrap();
    let mut after = (*before).clone();
    add_plane(&mut after, 501, cap);
    history("b", vec![state(2, after), state(1, (*before).clone())])
}

/// No history has the name that the body context of the component gives, so
/// that name shows no state. The history of the Extrude does.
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
}

/// The recipe names no face. Face 103 lies 13 mm above the start.
#[test]
fn a_withdrawn_face_without_a_name_stays_the_target_in_the_other_occurrence() {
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

/// The recipe of the operand names face 3484, with which the cap at 18.5
/// agrees in the occurrence of the Extrude.
#[test]
fn a_group_that_selects_in_another_occurrence_takes_no_target_of_the_own_one() {
    for (own, elsewhere) in [(TARGET, true), (OWN, false)] {
        let (travel, sketch, scope, group, mut operand) = fixture();
        operand.resolved_active_face = Some(crate::ids::brep_face_id(3465));
        let id = operand.id.clone();
        let places = HashMap::from([(
            group.id.clone(),
            LimitPlaces {
                own: place(own, 1.0),
                target: place(TARGET, 1.7),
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
                scope_histories: &HashMap::new(),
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
