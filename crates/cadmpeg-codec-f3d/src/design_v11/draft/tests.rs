// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::{PostStep, Relation, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, SlopeAngle};

use crate::design_v11::body::tests::unclosed_groups::with_unclosed;
use crate::design_v11::body::tests::{
    entity, face_at, face_operand, group, names, noted_with, picks, reference, scope, Document,
    Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::{
    DesignDraftFlags, DesignDraftOperation, DesignDraftParting, DesignDraftTwoSided,
};
use crate::records::feature::input_state::DesignInputState;
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::Located;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::origin_types::{component_row, origin_design_types};

const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;
const ANCHOR: DesignOperandRole = DesignOperandRole::ROLE_0X21;

/// The identity of the XZ plane of the origin of `document`.
const XZ: u64 = 44;

fn stored(flags: Option<DesignDraftFlags>) -> DesignDraftOperation {
    DesignDraftOperation {
        angle: Angle::new(0.1).unwrap(),
        angle_record_index: 20,
        angle_offset: 0,
        opposite_angle_record_index: 21,
        opposite_angle_offset: 0,
        opposite_angle: Angle::new(0.2),
        flags,
    }
}

/// A draft whose anchor member is the XZ origin plane.
fn document(stored: Option<DesignDraftOperation>) -> Document {
    let mut scope = scope(DesignFeatureKind::Draft);
    if let DesignScopePayloadMut::Draft(slot) = scope.payload_mut() {
        *slot = stored;
    }
    let mut document = Document::new([scope])
        .groups([
            group(0, 100, &[101], ANCHOR),
            group(2, 110, &[111, 112], FACES),
        ])
        .entities([entity(101, XZ, None)]);
    document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    document
        .records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    document
}

fn draft(stated: &Stated) -> &Draft {
    let FeatureOperation::Draft(draft) = &stated.operation else {
        panic!("expected a draft")
    };
    draft
}

fn slope(value: f64) -> Option<Dimension<SlopeAngle>> {
    SlopeAngle::new(value).map(Dimension::Literal)
}

fn angle(stated: &Stated) -> Option<&DraftAngle> {
    draft(stated).sets[0].angle.as_ref()
}

#[test]
fn a_draft_states_its_faces_its_neutral_plane_and_the_pull_along_its_normal() {
    let stated = document(Some(stored(None))).stated();
    assert!(stated.complete());
    let draft = draft(&stated);
    assert_eq!(names(draft.sets[0].faces.as_ref().unwrap()), [111, 112]);
    assert_eq!(angle(&stated), slope(0.1).map(DraftAngle::One).as_ref());
    let neutral = draft.neutral.as_ref().unwrap();
    assert_eq!(
        picks(reference(&neutral.inputs[0]))[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container: None,
        }
    );
    let pull = draft.pull.as_ref().unwrap();
    let role = pull.inputs[0].role.as_ref().unwrap();
    assert_eq!(
        (role.subject, role.relation.clone()),
        (Subject::Whole, Relation::Perpendicular)
    );
    assert_eq!(
        pull.resolved.map(Vector3::from),
        Some(Vector3::new(0.0, 1.0, 0.0))
    );
    assert!(pull.after.is_empty());
    assert_eq!(draft.parting, None);
}

#[test]
fn a_flipped_draft_of_two_angles_states_the_side_of_its_pull_first() {
    for (flipped, two_sided, expected) in [
        (
            false,
            DesignDraftTwoSided::TwoAngles,
            DraftAngle::Two {
                first: slope(0.1),
                second: slope(0.2),
            },
        ),
        (
            true,
            DesignDraftTwoSided::TwoAngles,
            DraftAngle::Two {
                first: slope(-0.2),
                second: slope(-0.1),
            },
        ),
        (
            false,
            DesignDraftTwoSided::Symmetric,
            DraftAngle::Symmetric(slope(0.1).unwrap()),
        ),
        (
            true,
            DesignDraftTwoSided::Symmetric,
            DraftAngle::Symmetric(slope(-0.1).unwrap()),
        ),
    ] {
        let stated = document(Some(stored(Some(DesignDraftFlags {
            flipped,
            tangent_chain: true,
            two_sided: Some(two_sided),
            parting: None,
        }))))
        .stated();
        assert!(stated.complete());
        assert_eq!(angle(&stated), Some(&expected));
        let pull = draft(&stated).pull.as_ref().unwrap();
        let normal = if flipped { -1.0 } else { 1.0 };
        assert_eq!(
            pull.resolved.map(Vector3::from),
            Some(Vector3::new(0.0, normal, 0.0))
        );
        assert_eq!(
            pull.after == [PostStep::Flip(Dimension::Literal(true))],
            flipped
        );
        let faces = draft(&stated).sets[0].faces.as_ref().unwrap();
        let Picks::Rule {
            terms,
            resolved: Some(resolved),
            ..
        } = &faces.picks
        else {
            panic!("expected the stored set")
        };
        assert!(terms.is_empty());
        assert_eq!(resolved.as_slice().len(), 2);
        assert_eq!(
            draft(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:tangent_chain")],
            NativeOption::Bool(Dimension::Literal(true))
        );
    }
}

#[test]
fn two_anchor_groups_of_which_one_is_a_plane_part_the_faces() {
    let stated = document(Some(stored(None)))
        .groups([group(5, 120, &[121], ANCHOR)])
        .stated();
    assert!(stated.complete());
    let draft = draft(&stated);
    assert_eq!(draft.neutral, None);
    assert_eq!(names(draft.parting.as_ref().unwrap()), [121]);
    let pull = draft.pull.as_ref().unwrap();
    assert_eq!(names(reference(&pull.inputs[0])), [101]);
}

/// One of the two anchor groups of the legacy layout does not close. A read
/// prologue of the neutral-plane form names one anchor.
#[test]
fn an_anchor_beside_an_unclosed_group_is_the_neutral_plane_only_with_a_read_prologue() {
    let flags = DesignDraftFlags {
        flipped: false,
        tangent_chain: false,
        two_sided: None,
        parting: None,
    };
    for (flags, unclosed, read) in [
        (None, true, false),
        (None, false, true),
        (Some(flags), true, true),
    ] {
        let mut document = document(Some(stored(flags)));
        let scope = &mut document.records.design_parameter_scopes[0];
        *scope = with_unclosed(
            scope.clone(),
            &[100, 101, 110, 111, 112, 120],
            if unclosed { &[120] } else { &[] },
        );
        let stated = document.stated();
        let draft = draft(&stated);
        assert_eq!(draft.parting, None);
        assert_eq!(draft.neutral.as_ref().unwrap().resolved.is_some(), read);
        assert_eq!(draft.pull.as_ref().unwrap().resolved.is_some(), read);
        assert_eq!(stated.lost("the neutral plane"), !read);
        assert_eq!(
            stated.lost("each construction group that does not close, at the records {120}"),
            unclosed
        );
    }
}

#[test]
fn the_controls_of_a_parting_draft_are_native_options() {
    let located = |value| Located { value, offset: 0 };
    let stated = document(Some(stored(Some(DesignDraftFlags {
        flipped: false,
        tangent_chain: false,
        two_sided: None,
        parting: Some(DesignDraftParting {
            form: 3,
            moving_direction: Some(1),
            mode: 2,
            prefix_scalars: [0.5, 1.5].map(crate::test_support::real),
            boundary_flag: true,
            fixed_edges: Some(located(140)),
            pull: located(100),
            tool: located(130),
            faces: located(110),
        }),
    }))))
    .groups([
        group(5, 130, &[131], DesignOperandRole::BODIES_B),
        group(7, 140, &[141], DesignOperandRole::BODIES_B),
    ])
    .stated();
    assert!(stated.noted(F3dLossCode::DraftPartingControlsPartial));
    assert!(stated.complete());
    let draft = draft(&stated);
    assert_eq!(names(draft.parting.as_ref().unwrap()), [131]);
    assert_eq!(names(draft.sets[0].fixed.as_ref().unwrap()), [141]);
    let option = |name| draft.native_options.get(&name);
    assert_eq!(
        option(cadmpeg_ir::codec_name!("f3d:draft_mode")),
        Some(&NativeOption::Integer(Dimension::Literal(2)))
    );
    assert_eq!(
        option(cadmpeg_ir::codec_name!("f3d:draft_moving_direction")),
        Some(&NativeOption::Integer(Dimension::Literal(1)))
    );
    assert_eq!(angle(&stated), slope(0.1).map(DraftAngle::One).as_ref());
    assert_eq!(
        option(cadmpeg_ir::codec_name!("f3d:draft_opposite_angle")),
        Angle::new(0.2)
            .map(|angle| NativeOption::Angle(Dimension::Literal(angle)))
            .as_ref()
    );
}

/// Both anchor groups of a fixed parting line have the role of an anchor. The
/// angles of its two sides are typed, and a flipped pull exchanges them.
#[test]
fn a_fixed_parting_line_states_the_angles_of_its_sides() {
    let located = |value| Located { value, offset: 0 };
    for (mode, flipped, expected) in [
        (1, false, DraftAngle::One(slope(0.1).unwrap())),
        (
            2,
            false,
            DraftAngle::Two {
                first: slope(0.1),
                second: slope(0.2),
            },
        ),
        (
            2,
            true,
            DraftAngle::Two {
                first: slope(-0.2),
                second: slope(-0.1),
            },
        ),
        (3, false, DraftAngle::Symmetric(slope(0.1).unwrap())),
    ] {
        let stated = document(Some(stored(Some(DesignDraftFlags {
            flipped,
            tangent_chain: false,
            two_sided: None,
            parting: Some(DesignDraftParting {
                form: 2,
                moving_direction: None,
                mode,
                prefix_scalars: [1.5, 0.5].map(crate::test_support::real),
                boundary_flag: false,
                fixed_edges: None,
                pull: located(100),
                tool: located(130),
                faces: located(110),
            }),
        }))))
        .groups([group(5, 130, &[131], ANCHOR)])
        .stated();
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::DraftPartingControlsPartial,
                "with the flipped pull as those of a neutral plane"
            ),
            flipped
        );
        assert!(stated.noted(F3dLossCode::DraftPartingControlsPartial));
        assert!(stated.complete());
        assert_eq!(angle(&stated), Some(&expected), "mode {mode}");
        let draft = draft(&stated);
        assert_eq!(names(draft.parting.as_ref().unwrap()), [131]);
        assert_eq!(
            draft
                .native_options
                .contains_key(&cadmpeg_ir::codec_name!("f3d:draft_mode")),
            mode == 1
        );
        assert_eq!(
            draft
                .native_options
                .get(&cadmpeg_ir::codec_name!("f3d:draft_opposite_angle")),
            (mode != 2)
                .then(|| NativeOption::Angle(Dimension::Literal(Angle::new(0.2).unwrap())))
                .as_ref(),
            "mode {mode}"
        );
    }
}

#[test]
fn a_draft_without_its_operands_names_each_of_them() {
    let stated = document(None).stated();
    assert!(stated.noted(F3dLossCode::DraftNeutralAnchorAssumed));
    assert!(stated.marked);
    assert!(stated.lost("the angle"));

    let mut empty = document(Some(stored(None)));
    empty.records.design_construction_operand_groups.clear();
    let stated = empty.stated();
    assert!(!stated.marked);
    assert!(stated.lost("the drafted faces, the neutral plane"));
}

fn stored_angle() -> DesignDraftOperation {
    let mut draft = stored(None);
    draft.angle = Angle::new(std::f64::consts::PI).unwrap();
    draft
}

#[test]
fn an_angle_outside_the_slope_domain_is_not_stated() {
    let stated = document(Some(stored_angle())).stated();
    assert!(stated.marked);
    assert!(stated.lost("the angle"));
    assert_eq!(angle(&stated), None);
}

/// A draft whose anchor member is the face at height 5 of the state before it.
fn face_document(flags: Option<DesignDraftFlags>, reversed: bool) -> Document {
    let mut document = document(Some(stored(flags)));
    document.records.design_entity_selection_operands.clear();
    document
        .records
        .design_face_operands
        .push(face_operand(101, 7));
    let scope = &mut document.records.design_parameter_scopes[0];
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut face = face_at(7, 5.0);
    face.reversed = reversed;
    scope.input_states = vec![DesignInputState {
        state_id: 4,
        empty: false,
        entities: vec![face],
    }];
    document
}

#[test]
fn a_neutral_face_gives_its_plane_and_the_pull_out_of_the_body() {
    for (reversed, flipped, pull_z) in [
        (false, false, 1.0),
        (true, false, -1.0),
        (false, true, -1.0),
        (true, true, 1.0),
    ] {
        let flags = DesignDraftFlags {
            flipped,
            ..DesignDraftFlags::default()
        };
        let stated = face_document(Some(flags), reversed).stated();
        assert!(!stated.noted(F3dLossCode::DraftNeutralAnchorAssumed));
        let draft = draft(&stated);
        let plane = draft.neutral.as_ref().unwrap().resolved.as_ref().unwrap();
        assert_eq!(plane.origin.get().z, 5.0);
        assert_eq!(
            Vector3::from(plane.normal).z,
            if reversed { -1.0 } else { 1.0 }
        );
        assert_eq!(
            Vector3::from(draft.pull.as_ref().unwrap().resolved.unwrap()).z,
            pull_z
        );
    }
}

#[test]
fn a_draft_whose_side_is_not_read_is_stated_unflipped_with_a_loss() {
    let stated = face_document(None, true).stated();
    assert!(stated.noted(F3dLossCode::DraftSidesAssumed));
    assert!(!stated.noted(F3dLossCode::DraftNeutralAnchorAssumed));
    let pull = draft(&stated).pull.as_ref().unwrap();
    assert_eq!(Vector3::from(pull.resolved.unwrap()).z, -1.0);
    assert!(pull.after.is_empty());

    assert!(document(None)
        .stated()
        .noted(F3dLossCode::DraftSidesAssumed));
    let read = face_document(Some(DesignDraftFlags::default()), true).stated();
    assert!(!read.noted(F3dLossCode::DraftSidesAssumed));
}

#[test]
fn a_neutral_face_without_a_state_stays_assumed() {
    let mut stateless = face_document(Some(DesignDraftFlags::default()), false);
    stateless.records.design_parameter_scopes[0]
        .input_states
        .clear();
    let stated = stateless.stated();
    assert!(stated.noted(F3dLossCode::DraftNeutralAnchorAssumed));
    assert_eq!(draft(&stated).neutral.as_ref().unwrap().resolved, None);
}

/// A member that selects several faces states a plane when they lie in one
/// plane and have one outward side.
#[test]
fn several_neutral_faces_state_the_plane_that_they_share() {
    for (height, reversed, shared) in [(5.0, false, true), (5.0, true, false), (6.0, false, false)]
    {
        let mut document = face_document(Some(DesignDraftFlags::default()), false);
        document.records.design_face_operands[0].resolved_face_slots = vec![7, 8];
        let mut second = face_at(8, height);
        second.reversed = reversed;
        document.records.design_parameter_scopes[0].input_states[0]
            .entities
            .push(second);
        let stated = document.stated();
        let neutral = draft(&stated).neutral.as_ref().unwrap();
        assert_eq!(
            neutral.resolved.as_ref().map(|plane| plane.origin.get().z),
            shared.then_some(5.0)
        );
        assert_eq!(
            stated.noted(F3dLossCode::DraftNeutralAnchorAssumed),
            !shared
        );
    }
}
