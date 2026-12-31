// SPDX-License-Identifier: Apache-2.0
//! The nullable reference slots of an Extrude, in both reference spellings.

use super::super::extrude::extrude_reference_slots;
use crate::design::decode::operands::extrude_roles::assign_extrude_face_roles;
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

/// The slots behind the fixed fields of an operation at offset zero, and the
/// offset of the first side extent behind them.
fn slot_bytes(typed: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; LEN];
    for slot in SLOTS {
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

fn scope(typed: bool, first_side: usize) -> DesignParameterScope {
    let mut form = prologue(
        DesignExtrudeExtent::OneSidedToFace,
        DesignExtrudeStart::FromFace,
    );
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
        let (bytes, first_side) = slot_bytes(typed);
        let scope = scope(typed, first_side);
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
