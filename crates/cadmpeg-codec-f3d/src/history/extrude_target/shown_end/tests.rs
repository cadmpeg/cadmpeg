// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::super::absent_sketch::tests::moved_to;
use super::super::other_component::LimitFaces;
use super::super::tests::fixture;
use super::super::{Target, Targets};
use super::{of_moved_faces, read, state, Inputs};
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::end_face::tests::{
    in_step, inclined, raised, square, whole,
};
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::test_support::extrusion::{extrusion, prologue, shifted_mut, travel};
use crate::test_support::history::unlocated_recipe_reference;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignExtrudeOutsideTarget, DesignExtrudeShownEnd,
    DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity,
};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

struct Case {
    extent: DesignExtrudeExtent,
    start: DesignExtrudeStart,
    extend: u32,
    solid: bool,
    offset: Option<f64>,
    group: DesignConstructionOperandGroup,
    operand: DesignFaceOperand,
    targets: Targets,
    limit_faces: LimitFaces,
    places: HashMap<String, LimitPlaces>,
    history: AsmHistory,
}

/// A New Body up to the height 3 whose target has no face.
fn lost() -> Case {
    let (_, _, _, group, mut operand) = fixture();
    operand.recipe_references.clear();
    operand.candidate_faces.clear();
    operand.preceding_candidate_faces.clear();
    operand.unreferenced_candidate_faces.clear();
    Case {
        extent: DesignExtrudeExtent::OneSidedToFace,
        start: DesignExtrudeStart::ProfilePlane,
        extend: 1,
        solid: true,
        offset: Some(0.0),
        group,
        operand,
        targets: Targets::new(),
        limit_faces: LimitFaces::new(),
        places: HashMap::new(),
        history: raised(3.0),
    }
}

fn limit_place(context: &str, keys: &[&str]) -> LimitPlace {
    LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: keys
                .iter()
                .map(|key| (*key).to_owned().try_into().unwrap())
                .collect(),
            placement: SketchPlacementMatrix::IDENTITY,
        },
    }
}

/// A New Body up to an inclined plane whose target has the name `4` of the
/// Design reference 71 in the occurrence 2 of another component.
fn outside() -> Case {
    let mut case = lost();
    let mut prefix = vec![0; 10];
    for value in [1_u32, 3, 4] {
        prefix.extend_from_slice(&value.to_le_bytes());
    }
    case.operand.recipe_prefix_bytes = prefix.into();
    case.operand.recipe_references = vec![unlocated_recipe_reference(1, "4", 71, &[])];
    case.places.insert(
        case.group.id.clone(),
        LimitPlaces {
            own: limit_place("11111111-1111-4111-8111-111111111111", &[]),
            target: limit_place("22222222-2222-4222-8222-222222222222", &["2"]),
            confirmed: None,
        },
    );
    case.history = inclined();
    case
}

/// A face in another occurrence that limits the Extrude through the group
/// `group_record_index`.
fn limit_face(group_record_index: u32) -> (String, DesignExtrudeLimitFace) {
    let place = |key: &str| DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    };
    let face = DesignExtrudeLimitFace {
        group_record_index,
        record_index: 110,
        own: place("1"),
        target: place("2"),
        brep_source: "a.smbh".into(),
        state_id: 3,
        face: DesignInputEntity {
            entity: DesignGroupEntity::Face,
            slot: 7,
            witness: cadmpeg_ir::design::selection::Witness::default(),
            reversed: false,
            plain_edge: false,
        },
        by_own_name: false,
    };
    ("f3d:test:scope#1424".into(), face)
}

impl Case {
    fn scope(&self) -> DesignParameterScope {
        let (_, _, mut scope, _, _) = fixture();
        in_step(&mut scope);
        let mut prologue = prologue(self.extent, self.start);
        let common = shifted_mut(&mut prologue).unwrap();
        common.direction_face_extend_values = [1, self.extend];
        common.solid_operation = self.solid;
        let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
            panic!("an Extrude scope");
        };
        *payload = Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue),
            ..DesignExtrudeScope::default()
        });
        scope
    }

    fn travel(&self) -> ExtrudeTravel {
        let end = TravelEnd::Faces {
            group: self.group.id.clone(),
            offset: self.offset,
        };
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end))
    }

    fn read(&self) -> Option<DesignExtrudeShownEnd> {
        self.shown(None)
    }

    /// The end at the end face, or at the face that the Extrude moves by
    /// `moved`.
    fn shown(&self, moved: Option<f64>) -> Option<DesignExtrudeShownEnd> {
        self.step(moved).extrude_shown_end()
    }

    fn stated(&self) -> DesignParameterScope {
        self.step(None)
    }

    fn step(&self, moved: Option<f64>) -> DesignParameterScope {
        let (sketch, entities) = square();
        let mut scopes = [self.scope()];
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = ScopeHistories::default();
        let operands = Operands::of(std::slice::from_ref(&self.operand));
        let found = {
            let extrusion = extrusion(&scopes[0], whole(&sketch), self.travel());
            crate::test_support::with_decode_context(|ctx| {
                let extrusions = std::slice::from_ref(&extrusion);
                let inputs = Inputs {
                    sketches: std::slice::from_ref(&sketch),
                    groups: std::slice::from_ref(&self.group),
                    operands: &operands,
                    targets: &self.targets,
                    limit_faces: &self.limit_faces,
                    places: &self.places,
                    resolution: ExtrudeProfileResolution {
                        entities: &entities,
                        spatial_sketches: &[],
                        spatial_entities: &[],
                        histories: std::slice::from_ref(&self.history),
                        scope_histories: &scope_histories,
                        linear_tolerance: 1.0e-6,
                        angular_tolerance: 1.0e-6,
                        profile_work: &profile_work,
                        ctx,
                    },
                };
                match moved {
                    Some(end) => {
                        let profile = moved_to(extrusion.scope, end);
                        of_moved_faces(extrusions, &[profile], &inputs)
                    }
                    None => read(extrusions, &inputs),
                }
            })
            .unwrap()
        };
        state(&mut scopes, found);
        let [scope] = scopes;
        scope
    }
}

#[test]
fn the_end_face_shows_the_end_at_a_target_without_a_face() {
    let case = lost();
    let end = case.read().unwrap();
    assert_eq!(end.group_record_index, case.group.record_index);
    assert_eq!(end.record_index, case.operand.record_index());
    assert!((end.height.get() - 3.0).abs() < 1.0e-9);
}

#[test]
fn a_moved_face_shows_the_end_at_a_target_without_a_face() {
    let case = lost();
    let end = case.shown(Some(-2.0)).unwrap();
    assert_eq!(end.group_record_index, case.group.record_index);
    assert_eq!(end.record_index, case.operand.record_index());
    assert!((end.height.get() + 2.0).abs() < 1.0e-9);
}

#[test]
fn the_limit_face_of_another_group_leaves_the_end_to_the_end_face() {
    let mut case = lost();
    let bound = limit_face(case.group.record_index + 1);
    case.limit_faces.push(bound);
    assert!(case.read().is_some());
}

#[test]
fn an_end_of_another_form_or_with_a_face_is_not_read_from_the_end_face() {
    type Change = fn(&mut Case);
    let changes: [(&str, Change); 9] = [
        ("two sides", |case| {
            case.extent = DesignExtrudeExtent::TwoSidedToFaces;
        }),
        ("an offset start", |case| {
            case.start = DesignExtrudeStart::OffsetProfilePlane;
        }),
        ("the faces that adjoin the target", |case| case.extend = 2),
        ("a surface", |case| case.solid = false),
        ("an offset from the target", |case| case.offset = Some(2.0)),
        ("an unread offset", |case| case.offset = None),
        ("a resolved face", |case| {
            case.operand.resolved_face_slots = vec![3465];
        }),
        ("several bound faces", |case| {
            case.operand.recipe_face_bindings = Some(vec![3465, 3484]);
        }),
        ("a target face in another occurrence", |case| {
            let bound = limit_face(case.group.record_index);
            case.limit_faces.push(bound);
        }),
    ];
    for (name, change) in changes {
        let mut case = lost();
        change(&mut case);
        assert_eq!(case.read(), None, "{name}");
        assert_eq!(case.shown(Some(-2.0)), None, "{name}");
    }

    let face = cadmpeg_f3d_native::ids::brep_face_id(3465);
    let mut candidate = lost();
    candidate.operand.preceding_candidate_faces = vec![face];
    assert_eq!(candidate.read(), None);

    let mut selected = lost();
    let target = Target {
        group: selected.group.id.clone(),
        face: Some((1, 3465)),
    };
    selected
        .targets
        .insert("f3d:test:scope#1424".into(), target);
    assert_eq!(selected.read(), None);
}

#[test]
fn an_inclined_end_face_keeps_the_names_of_a_target_in_another_occurrence() {
    let case = outside();
    let scope = case.stated();
    assert_eq!(scope.extrude_shown_end(), None);
    let [target] = scope.extrude_outside_targets() else {
        panic!("one target: {:?}", scope.extrude_outside_targets())
    };
    assert_eq!(target.group_record_index, case.group.record_index);
    assert_eq!(target.record_index, case.operand.record_index());
    let places = &case.places[&case.group.id];
    assert_eq!(target.own, places.own.place);
    assert_eq!(target.target, places.target.place);
    let [name] = target.names.as_slice() else {
        panic!("one name: {target:?}")
    };
    assert_eq!((name.token.as_str(), name.design_reference), ("4", 71));
    let normal = cadmpeg_ir::math::Vector3::from(target.end_normal);
    assert!(normal.x.abs() > 0.1 && normal.z.abs() > 0.1, "{normal:?}");
}

#[test]
fn a_target_without_a_place_a_name_or_an_end_plane_is_not_kept() {
    type Change = fn(&mut Case);
    let changes: [(&str, Change); 7] = [
        ("no places", |case| case.places.clear()),
        ("an Extrude below the root component", |case| {
            let places = case.places.get_mut(&case.group.id).unwrap();
            places.own = limit_place("11111111-1111-4111-8111-111111111111", &["1"]);
        }),
        ("a target two occurrences deep", |case| {
            let places = case.places.get_mut(&case.group.id).unwrap();
            places.target = limit_place("22222222-2222-4222-8222-222222222222", &["2", "3"]);
        }),
        ("one component", |case| {
            let places = case.places.get_mut(&case.group.id).unwrap();
            places.target.context = places.own.context.clone();
        }),
        ("no name", |case| case.operand.recipe_references.clear()),
        ("an offset", |case| case.offset = Some(2.0)),
        ("the faces that adjoin the target", |case| case.extend = 2),
    ];
    for (name, change) in changes {
        let mut case = outside();
        change(&mut case);
        let scope = case.stated();
        let kept: &[DesignExtrudeOutsideTarget] = scope.extrude_outside_targets();
        assert!(kept.is_empty(), "{name}");
    }

    let mut level = outside();
    level.history = raised(3.0);
    let scope = level.stated();
    assert!(scope.extrude_shown_end().is_some());
    assert!(scope.extrude_outside_targets().is_empty());
}
