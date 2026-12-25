// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;

use super::super::tests::{
    arrangement, entity, history, install_expressions, operation, project_history, sketch,
};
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
fn a_topology_optimization_is_reported_as_a_native_construction() {
    assert_eq!(
        of(
            vec![operation("a", "TOPOLOGY_OPTIMIZATION", Definition::TopologyOptimization)],
            NxLossCode::FeatureNativeKindRetained,
        ),
        ["The construction of these NX feature operations is not stated; their labels are retained as native: TOPOLOGY_OPTIMIZATION (1)."]
    );
}

#[test]
fn an_unread_operand_is_charged_by_the_label_of_its_operation() {
    let operations = || {
        vec![
            operation("a", "THRU_CURVE", Definition::Loft),
            operation("b", "CHAMFER", Definition::Chamfer),
            operation("c", "DATUM_AXIS", Definition::Datum(DatumKind::Axis)),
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

#[test]
fn each_unread_state_is_charged_once() {
    let code = NxLossCode::FeatureSuppressionUnresolved;
    assert_eq!(
        of(vec![native("a", "TUBE"), native("b", "TUBE")], code),
        ["The decoder reads no suppression state of the 2 NX feature operation(s)."]
    );
    assert_eq!(of(Vec::new(), code), Vec::<String>::new());
    let arranged = History {
        arrangements: vec![arrangement(0, "Default", true)],
        ..History::default()
    };
    assert_eq!(
        charged(
            &mut CadIr::empty(),
            &arranged,
            NxLossCode::ConfigurationStateUnresolved
        ),
        ["The decoder reads no component suppression and no positioning of the 1 NX arrangement(s)."]
    );
}

#[test]
fn a_native_sketch_entity_is_charged() {
    let code = NxLossCode::SketchNativeSemantics;
    let mut drawn = sketch("a");
    let Definition::Sketch(record) = &mut drawn.definition else {
        panic!("a sketch");
    };
    record.entities = vec![entity("0"), entity("1")];
    assert_eq!(
        of(vec![drawn], code),
        ["2 NX sketch entit(ies) state their native class and no solved curve."]
    );
    assert_eq!(of(vec![sketch("a")], code), Vec::<String>::new());
}

#[test]
fn an_expression_of_unresolved_names_is_charged_by_id() {
    let mut ir = CadIr::empty();
    install_expressions(
        &mut ir,
        &[("p1", "p1", "10", None), ("p2", "p2", "p3 + 1", None)],
    );
    assert_eq!(
        charged(
            &mut ir,
            &History::default(),
            NxLossCode::ExpressionParameterIncomplete
        ),
        ["The decoder does not read the unit or a name of the formula of 1 NX expression(s): nx:om-entry-0:parameter#p2."]
    );
}

#[test]
fn a_symbolic_thread_with_a_read_designation_and_face_is_charged() {
    use crate::native::operation::{FaceOperand, SymbolicThread};

    let size = cadmpeg_ir::scalar::PositiveLength::new(3.0);
    let thread = SymbolicThread {
        face: FaceOperand::Native("thread".to_owned()),
        diameter: size,
        pitch: size,
        standard: Some(cadmpeg_ir::design::ops::dressup::StandardSize {
            standard: cadmpeg_core::nonblank_literal!("UNC"),
            kind: None,
            size: None,
            class: None,
        }),
        mode: None,
    };
    assert_eq!(
        of(
            vec![operation(
                "a",
                "SYMBOLIC_THREAD",
                Definition::SymbolicThread(thread),
            )],
            NxLossCode::FeatureConstructionIncomplete,
        ),
        ["The decoder does not read every operand of these NX feature operations: SYMBOLIC_THREAD (1)."]
    );
}
