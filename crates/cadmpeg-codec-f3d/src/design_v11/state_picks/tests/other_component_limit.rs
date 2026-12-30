// SPDX-License-Identifier: Apache-2.0
//! The limit face of an Extrude in another component.

use crate::history::scope_histories::ScopeHistories;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::selection::{Picked, Witness};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::losses::charged_kind;

use super::*;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const FACE: &str = "f3d:brep/a.smbh/brep:entity#7";
const OWN_FACE: &str = "f3d:brep/a.smbh/brep:entity#8";

fn place(key: &str) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

/// component. The pick has the witness of the face where `reached`, and an
/// occurrence as its context where `placed`. The operand keeps the faces `own`
/// of the component of the Extrude.
fn resolved(reached: bool, placed: bool, own: Vec<i64>) -> (Picked, usize) {
    resolved_facing(false, reached, placed, own)
}

/// [`resolved`], where the face looks against the normal of its surface where
/// `reversed`, and the pick then states the outward normal.
fn resolved_facing(reversed: bool, reached: bool, placed: bool, own: Vec<i64>) -> (Picked, usize) {
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let witness = Witness {
        surface: Some(InlineSurface::Plane(plane)),
        ..Witness::default()
    };
    let entity = DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: 7,
        witness,
        reversed,
        plain_edge: false,
    };
    let stated = entity.outward_witness();
    let scope = scope_at(
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_limit_faces: vec![DesignExtrudeLimitFace {
                group_record_index: 100,
                record_index: 101,
                own: place("1"),
                target: place("2"),
                brep_source: "a.smbh".into(),
                state_id: 3,
                face: entity,
                by_own_name: false,
            }],
            ..DesignExtrudeScope::default()
        })),
        SCOPE,
    );
    let mut pick = native(101);
    if reached {
        pick["witness"] = json::to_value(&stated).unwrap();
    }
    if placed {
        pick["context"] = cadmpeg_core::json!({
            "kind": "occurrence",
            "value": [{"occurrence": {"kind": "occurrence", "value": "f3d:model:occurrence#2"}}]
        });
    }
    let operation = json::from_value(cadmpeg_core::json!({
        "kind": "extrude",
        "value": {
            "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
            "direction": {"kind": "profile_normal"},
            "origin": {"kind": "profile_plane"},
            "span": {
                "kind": "between",
                "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": {
                    "at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}
                }}}
            },
            "output": {"body": {"kind": "solid"}},
            "native_options": {},
            "source_settings": {}
        }
    }))
    .unwrap();
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let base_id = base.id.clone();
    let extrude = feature("f3d:model:feature#extrude-2", Some(&scope.id), operation);
    let mut topology = Topology::default();
    topology.faces.push(bare_face(FACE));
    topology.faces.push(bare_face(OWN_FACE));
    let (mut ir, definition) = base_ir(vec![base, extrude], Some((&base_id, topology)));
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_face_operands.push(face_operand(101, 0, own));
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
    let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
        panic!("expected an extrude")
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("expected a span")
    };
    let Limit::ToGeometry { target, .. } = &**end else {
        panic!("expected a target")
    };
    let Picks::Named(members) = &target.picks else {
        panic!("expected named picks")
    };
    let charged = charged_kind(
        &losses,
        &F3dLossCode::FeatureExtrudeLimitFaceUnresolved.kind(),
    )
    .len();
    (members.as_slice()[0].clone(), charged)
}

#[test]
fn a_limit_in_the_component_of_the_feature_resolves_in_the_input_state() {
    for own in [vec![], vec![8]] {
        let (pick, charged) = resolved(true, false, own);
        let face = EntityRef::Face(FaceId::mint(FACE).unwrap());
        assert_eq!((pick.resolved, charged), (Some(vec![face]), 0));
    }
}

#[test]
fn a_limit_in_an_occurrence_that_the_design_does_not_hold_stays_native() {
    let (pick, charged) = resolved(false, false, vec![]);
    assert_eq!((pick.resolved, charged), (None, 1));
}

#[test]
fn a_pick_without_the_witness_of_its_limit_takes_the_face_that_its_operand_keeps() {
    let (pick, charged) = resolved(false, false, vec![8]);
    let face = EntityRef::Face(FaceId::mint(OWN_FACE).unwrap());
    assert_eq!((pick.resolved, charged), (Some(vec![face]), 0));
}

#[test]
fn unresolved_face_pick_gets_unresolved_reason() {
    use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
    let (pick, charged) = resolved(false, false, vec![999]);
    assert_eq!((pick.resolved, charged), (None, 1));
    assert_eq!(
        pick.resolution,
        Some(PickResolution::Unresolved(UnresolvedPick::new(
            UnresolvedPickReason::NotFound
        ))),
        "expected Unresolved(NotFound) for absent face slot, got {:?}",
        pick.resolution
    );
}

#[test]
fn unresolved_face_pick_with_candidate_slots_resolves_face_candidates() {
    use cadmpeg_f3d_native::records::identity::Located;
    use cadmpeg_f3d_native::records::topology::construction::{
        DesignConstructionOperandGroup, DesignConstructionOperandRole, DesignGroupSelection,
        DesignMemberEvidence, DesignUnresolvedMember, DesignUnresolvedMemberReason,
    };
    use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
    use cadmpeg_ir::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};

    let scope = scope_at(
        DesignScopePayload::Extrude(Some(DesignExtrudeScope::default())),
        SCOPE,
    );
    let pick = native(101);
    let operation = json::from_value(cadmpeg_core::json!({
        "kind": "extrude",
        "value": {
            "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
            "direction": {"kind": "profile_normal"},
            "origin": {"kind": "profile_plane"},
            "span": {
                "kind": "between",
                "start": {"kind": "at_origin"},
                "end": {"kind": "to_geometry", "value": {"target": {
                    "at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}
                }}}
            },
            "output": {"body": {"kind": "solid"}},
            "native_options": {},
            "source_settings": {}
        }
    }))
    .unwrap();
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let base_id = base.id.clone();
    let extrude = feature("f3d:model:feature#extrude-2", Some(&scope.id), operation);
    let mut topology = Topology::default();
    topology.faces.push(bare_face(FACE));
    topology.faces.push(bare_face(OWN_FACE));
    let (mut ir, definition) = base_ir(vec![base, extrude], Some((&base_id, topology)));
    let mut group =
        DesignConstructionOperandGroup::try_from(crate::design::test_support::operand_group_draft(
            format!("{STREAM}:design-construction-operand-group#100"),
            scope.record_index,
            100,
            vec![Located {
                value: 101,
                offset: 0,
            }],
            DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A),
        ))
        .unwrap();
    group.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Face,
        state_id: 3,
        member_slots: vec![None],
        slots: Vec::new(),
        inferred: false,
        member_evidence: vec![Some(DesignMemberEvidence::Unresolved(
            DesignUnresolvedMember {
                reason: DesignUnresolvedMemberReason::MultipleCandidates,
                candidate_slots: vec![7, 8],
            },
        ))],
    });
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records.design_construction_operand_groups.push(group);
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
    let FeatureOperation::Extrude(extrude) = &ir.design.features[1].definition.operation else {
        panic!("expected extrude")
    };
    let Some(Span::Between { end, .. }) = &extrude.span else {
        panic!("expected between span")
    };
    let Limit::ToGeometry { target, .. } = end.as_ref() else {
        panic!("expected to_geometry limit")
    };
    let cadmpeg_ir::design::selection::Picks::Named(members) = &target.picks else {
        panic!("expected named picks")
    };
    let expected = vec![
        EntityRef::Face(FaceId::mint(FACE).unwrap()),
        EntityRef::Face(FaceId::mint(OWN_FACE).unwrap()),
    ];
    assert_eq!(
        members.as_slice()[0].resolution,
        Some(PickResolution::Unresolved(UnresolvedPick {
            candidates: Some(expected),
            ..UnresolvedPick::new(UnresolvedPickReason::MultipleCandidates)
        }))
    );
}

#[test]
fn a_limit_in_another_component_resolves_in_the_input_state() {
    for own in [vec![], vec![8]] {
        let (pick, charged) = resolved(true, true, own);
        let face = EntityRef::Face(FaceId::mint(FACE).unwrap());
        assert!(pick.context.is_some());
        assert_eq!((pick.resolved, charged), (Some(vec![face]), 0));
    }
}

#[test]
fn a_pick_with_the_outward_normal_of_a_reversed_face_resolves() {
    let (pick, _) = resolved_facing(true, true, true, vec![]);
    let face = EntityRef::Face(FaceId::mint(FACE).unwrap());
    assert_eq!(pick.resolved, Some(vec![face]));
}

#[test]
fn a_pick_in_another_component_takes_no_face_that_its_operand_keeps() {
    let (pick, _) = resolved(false, true, vec![8]);
    assert!(pick.context.is_some());
    assert_eq!(pick.resolved, None);
}
