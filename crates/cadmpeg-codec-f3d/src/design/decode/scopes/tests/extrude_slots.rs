// SPDX-License-Identifier: Apache-2.0
//! The nullable reference slots of an Extrude, in both reference spellings.

use super::super::extrude::extrude_reference_slots;
use crate::design::decode::operands::extrude_roles::{
    assign_extrude_face_roles, first_target_is_absent,
};
use crate::design::extrude_travel::LimitGroups;
use crate::layout::current_extrude_operation_fields::LEN;
use crate::test_support::extrusion::{group, prologue, shifted_mut};
use crate::test_support::push_reference_u64;
use crate::test_support::typed_reference_scopes::{parse, typed_reference, typed_scope_frame};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceRole, DesignOperandRole,
};

const SLOTS: [Option<u32>; 7] = [Some(701), None, None, Some(702), None, Some(703), Some(704)];

/// The extents that end each of two sides at a target.
const TWO_TARGETS: [DesignExtrudeExtent; 3] = [
    DesignExtrudeExtent::TwoSidedToFaces,
    DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
    DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
];

/// The slots behind the fixed fields of an operation at offset zero, and the
/// offset of the first side extent behind them.
fn slot_bytes(slots: [Option<u32>; 7], typed: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; LEN];
    for slot in slots {
        match slot {
            Some(target) if typed => typed_reference(&mut bytes, target),
            Some(target) => push_reference_u64(&mut bytes, u64::from(target)),
            None => bytes.push(0),
        }
    }
    let end = bytes.len();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    (bytes, end)
}

fn scope(extent: DesignExtrudeExtent, typed: bool, first_side: usize) -> DesignParameterScope {
    let mut form = prologue(extent, DesignExtrudeStart::FromFace);
    shifted_mut(&mut form)
        .expect("reference-aware prologue")
        .side_extent_discriminator_offsets[0] = u64_from_index(first_side);
    let stored = DesignExtrudeScope {
        extrude_prologue: Some(form),
        ..DesignExtrudeScope::default()
    };
    if !typed {
        return DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:scope#226",
            DesignScopePayload::Extrude(Some(stored)),
            226,
        )
        .expect("a plain scope");
    }
    let mut scope = parse(&typed_scope_frame(5, "Extrude")).expect("a typed scope");
    let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *slot = Some(stored);
    scope
}

#[test]
fn the_face_group_in_the_seventh_slot_ends_a_to_face_extrude_in_both_spellings() {
    for typed in [false, true] {
        let (bytes, first_side) = slot_bytes(SLOTS, typed);
        let scope = scope(DesignExtrudeExtent::OneSidedToFace, typed, first_side);
        assert_eq!(scope.has_typed_references(), typed);
        let slots = extrude_reference_slots(&bytes, &scope);
        assert_eq!(slots, Some(SLOTS), "typed: {typed}");

        let faces = DesignConstructionOperandRole::Other(DesignOperandRole::FACES);
        let mut groups = [group(226, 704, &[705], faces)];
        assign_extrude_face_roles(&scope, &mut groups, slots.and_then(|slots| slots[6]));
        assert_eq!(
            groups[0].extrude_face_role(),
            Some(DesignExtrudeFaceRole::Termination)
        );
        let form = scope.extrude_prologue().expect("a prologue");
        assert!(LimitGroups::read(&scope, form, groups.iter()).start_absent);
    }
}

#[test]
fn a_two_sided_extrude_without_a_seventh_slot_names_the_target_of_its_second_side_alone() {
    use DesignConstructionOperandRole::Other;
    use DesignExtrudeFaceRole::{Start, Termination};

    let start = || group(226, 700, &[720], Other(DesignOperandRole::FACES));
    let end = |record| group(226, record, &[730], Other(DesignOperandRole::ROLE_0X12));
    let slots = |[fifth, sixth, seventh]: [Option<u32>; 3]| {
        [Some(701), None, None, Some(702), fifth, sixth, seventh]
    };
    for (typed, extent) in [false, true]
        .into_iter()
        .flat_map(|typed| TWO_TARGETS.map(|extent| (typed, extent)))
    {
        for (tail, ends, absent) in [
            ([Some(705), None, None], vec![end(705)], true),
            ([Some(705), Some(703), None], vec![end(705)], true),
            ([Some(706), None, None], vec![end(705)], false),
            ([Some(705), None, Some(703)], vec![end(705)], false),
            ([Some(705), None, None], vec![end(705), end(706)], false),
            ([Some(706), None, Some(705)], vec![end(705)], false),
            (
                [Some(706), None, Some(705)],
                vec![end(705), end(706)],
                false,
            ),
            ([None, None, Some(705)], vec![end(705)], false),
        ] {
            let (bytes, first_side) = slot_bytes(slots(tail), typed);
            let scope = scope(extent, typed, first_side);
            let read = extrude_reference_slots(&bytes, &scope);
            assert_eq!(read, Some(slots(tail)));
            let mut groups = vec![start()];
            groups.extend(ends);
            assign_extrude_face_roles(&scope, &mut groups, read.and_then(|slots| slots[6]));
            assert_eq!(groups[0].extrude_face_role(), Some(Start));
            assert!(groups[1..]
                .iter()
                .all(|group| group.extrude_face_role() == Some(Termination)));
            assert_eq!(
                first_target_is_absent(&scope, &groups, read),
                absent,
                "{tail:?}, typed: {typed}, {extent:?}"
            );
        }
    }
}

#[test]
fn two_sides_from_the_profile_plane_end_at_groups_of_both_termination_roles() {
    use DesignConstructionOperandRole::Other;

    let extent = DesignExtrudeExtent::TwoSidedToFaces;
    let mut form = scope(extent, false, 0);
    let prologue = prologue(extent, DesignExtrudeStart::ProfilePlane);
    form.extrude_mut().unwrap().extrude_prologue = Some(prologue);
    for roles in [
        [DesignOperandRole::ROLE_0X12, DesignOperandRole::FACES],
        [DesignOperandRole::ROLE_0X12, DesignOperandRole::ROLE_0X12],
    ] {
        let [first, second] = roles.map(Other);
        let mut groups = [
            group(226, 705, &[730], first),
            group(226, 706, &[740], second),
        ];
        assign_extrude_face_roles(&form, &mut groups, Some(705));
        let ends = LimitGroups::read(&form, prologue, groups.iter()).two_ends();
        assert_eq!(
            ends.map(|end| end.map(|group| group.record_index)),
            [Some(705), Some(706)],
            "{roles:?}"
        );
    }
}

#[test]
fn a_shape_target_beside_one_termination_group_leaves_no_absent_first_target() {
    use DesignConstructionOperandRole::Other;

    let slots = Some([Some(701), None, None, Some(702), Some(705), None, None]);
    let mut form = scope(DesignExtrudeExtent::TwoSidedToTargetsOptionTwo, false, 0);
    let prologue = prologue(
        DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
        DesignExtrudeStart::ProfilePlane,
    );
    form.extrude_mut().unwrap().extrude_prologue = Some(prologue);
    let end = group(226, 705, &[730], Other(DesignOperandRole::ROLE_0X12));
    let shape = group(226, 706, &[740], Other(DesignOperandRole::ROLE_0X5));
    for (mut groups, absent) in [(vec![end.clone()], true), (vec![end, shape], false)] {
        assign_extrude_face_roles(&form, &mut groups, None);
        assert_eq!(first_target_is_absent(&form, &groups, slots), absent);
    }
}
