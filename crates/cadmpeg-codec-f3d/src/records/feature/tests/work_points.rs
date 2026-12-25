// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::work_geometry::DesignWorkPointInput;

#[test]
fn work_point_rule_moves_resolved_input_without_cloning_carrier() {
    use crate::records::feature::work_geometry::{
        DesignWorkPointInputCarrier, DesignWorkPointRule,
    };

    let input = DesignWorkPointInput::try_new(
        7,
        14,
        Some(Box::new(DesignWorkPointInputCarrier::EdgeRecipe {
            operand_id: "f3d:Design/BulkStream.dat:edge#7".to_owned(),
        })),
    )
    .unwrap();
    let rule = DesignWorkPointRule::from_serialized(5, vec![input]).unwrap();
    assert!(matches!(
        rule.inputs()[0].carrier(),
        Some(DesignWorkPointInputCarrier::EdgeRecipe { operand_id })
            if operand_id == "f3d:Design/BulkStream.dat:edge#7"
    ));
}
