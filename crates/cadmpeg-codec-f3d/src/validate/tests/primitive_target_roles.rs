// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

fn scope(kind: DesignFeatureKind) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        kind,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The group of a primitive holds its target bodies.
#[test]
fn a_solid_primitive_admits_a_body_group_alone() {
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        for kind in [
            DesignFeatureKind::BoxPrimitive,
            DesignFeatureKind::CylinderPrimitive,
            DesignFeatureKind::SpherePrimitive,
            DesignFeatureKind::TorusPrimitive,
        ] {
            for (role, finding_count) in [
                (DesignOperandRole::BODIES_A, 0),
                (DesignOperandRole::BODIES_B, 0),
                (DesignOperandRole::PROFILE, 1),
            ] {
                let mut native = super::construction_group::native(true, false);
                native.design_parameter_scopes = vec![scope(kind.clone())];
                native.design_construction_operand_groups[0].operand_role =
                    DesignConstructionOperandRole::Other(role);
                let ctx = super::super::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::super::construction_operands::validate_construction_operand_groups(
                    &ctx,
                    &mut findings,
                );
                assert_eq!(findings.len(), finding_count, "{kind:?} {findings:?}");
            }
        }
    });
}
