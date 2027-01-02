// SPDX-License-Identifier: Apache-2.0

use super::super::absent_sketch::tests::moved_to;
use super::super::other_component::LimitFaces;
use super::super::tests::fixture;
use super::super::{Target, Targets};
use super::{of_moved_faces, read, state, Inputs};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::cap_regions::end_face::tests::{in_step, raised, square, whole};
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::test_support::extrusion::{extrusion, prologue, shifted_mut, travel};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignExtrudeShownEnd, DesignOccurrencePlace,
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
    }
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
        let (sketch, entities) = square();
        let mut scopes = [self.scope()];
        let profile_work = ProfileGeometryWork::new();
        let (histories, scope_histories) = ([raised(3.0)], ScopeHistories::default());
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
                    resolution: ExtrudeProfileResolution {
                        entities: &entities,
                        spatial_sketches: &[],
                        spatial_entities: &[],
                        histories: &histories,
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
        scopes[0].extrude_shown_end()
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
