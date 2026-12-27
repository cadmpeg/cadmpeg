// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;

use super::super::tests::{history, operation, project_history};
use super::*;
use crate::native::operation::{BodyOperand, DatumKind};

fn charged(ir: &mut CadIr, history: &History, code: NxLossCode) -> Vec<String> {
    project_history(ir, history)
        .into_iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message)
        .collect()
}

fn of(operations: Vec<Operation>, code: NxLossCode) -> Vec<String> {
    charged(&mut CadIr::empty(), &history(operations), code)
}

fn native(key: &str, label: &str) -> Operation {
    let parameters = BTreeMap::new();
    operation(key, label, Definition::Native { parameters })
}

#[test]
fn a_label_with_no_construction_is_charged_by_its_count() {
    assert_eq!(
        of(
            vec![
                native("a", "SWP104"),
                native("b", "TUBE"),
                native("c", "TUBE"),
                operation("d", "CHECKPOINT", Definition::HistoryNode),
            ],
            NxLossCode::FeatureNativeKindRetained,
        ),
        ["The construction of these NX feature operations is not stated; their labels are retained as native: SWP104 (1), TUBE (2)."]
    );
}

#[test]
fn an_unread_operand_is_charged_by_the_label_of_its_operation() {
    let operations = || {
        vec![
            operation("a", "THRU_CURVE", Definition::Loft),
            operation(
                "b",
                "CHAMFER",
                Definition::Chamfer(crate::native::operation::ChamferRecord::default()),
            ),
            operation("c", "DATUM_AXIS", Definition::Datum(DatumKind::Axis(None))),
            operation(
                "d",
                "DELETE",
                Definition::DeleteBody {
                    bodies: BodyOperand::Native("7".to_owned()),
                },
            ),
        ]
    };
    assert_eq!(
        of(
            operations(),
            NxLossCode::FeatureFamilyConstructionUnresolved
        ),
        ["The decoder reads the family and no operand of these NX feature operations: THRU_CURVE (1)."]
    );
    assert_eq!(
        of(operations(), NxLossCode::FeatureConstructionIncomplete),
        ["The decoder does not read every operand of these NX feature operations: CHAMFER (1), DATUM_AXIS (1), DELETE (1)."]
    );
}

#[test]
fn an_operation_of_read_operands_is_charged_no_construction() {
    let mut stored = operation("a", "BREP", Definition::StoredBrep);
    stored.outputs = vec![mint::<BodyId>("nx:s0:body#1")];
    let delete = operation(
        "b",
        "DELETE",
        Definition::DeleteBody {
            bodies: BodyOperand::local(
                vec!["nx:feature-history:feature-input#0".to_owned()],
                "7".to_owned(),
            ),
        },
    );
    assert_eq!(
        of(
            vec![stored, delete],
            NxLossCode::FeatureConstructionIncomplete
        ),
        Vec::<String>::new()
    );
}
