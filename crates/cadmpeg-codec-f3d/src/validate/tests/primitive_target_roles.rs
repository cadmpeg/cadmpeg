// SPDX-License-Identifier: Apache-2.0

use super::construction_group::{group_findings, native_with_scope};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// The group of a primitive holds its target bodies.
#[test]
fn a_solid_primitive_admits_a_body_group_alone() {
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
            let mut native = native_with_scope(kind.clone(), vec![100, 101]);
            native.design_construction_operand_groups[0].operand_role =
                DesignConstructionOperandRole::Other(role);
            let findings = group_findings(&native);
            assert_eq!(findings.len(), finding_count, "{kind:?} {findings:?}");
        }
    }
}
