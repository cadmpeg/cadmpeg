// SPDX-License-Identifier: Apache-2.0
//! The scope-reference ordinal before the extent of a shape target.

use super::super::parameter_scopes::shape_target_ordinal_valid;
use crate::records::feature::extrude::DesignExtrudeTargetOrdinal;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

const SCOPE: u32 = 1;
/// The record at place 0 of the reference table.
const FIRST_MEMBER: u32 = 90;

/// Whether a target ordinal at byte 87 holds in a scope whose group `ordinal`
/// is the one shape target, before a first-side extent at `extent_offset`.
fn holds(ordinal: u32, extent_offset: u64) -> bool {
    let record = FIRST_MEMBER + ordinal;
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
    let group = crate::test_support::extrusion::group(SCOPE, record, &[200], role);
    let stream = crate::ids::native_stream(&group.id).unwrap();
    let mut scope = DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated((90..96).collect());
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let target = DesignExtrudeTargetOrdinal {
        scope_reference_ordinal: ordinal,
        scope_reference_ordinal_offset: 87,
    };
    shape_target_ordinal_valid(&scope, target, extent_offset, std::iter::once(&group))
}

#[test]
fn the_through_all_value_is_no_shape_target_ordinal() {
    for ordinal in [0, 2, 3, 5] {
        assert!(holds(ordinal, 92), "ordinal {ordinal}");
        assert!(!holds(ordinal, 91), "ordinal {ordinal}");
    }
    assert!(!holds(4, 92));
}
