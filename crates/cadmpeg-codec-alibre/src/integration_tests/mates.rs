// SPDX-License-Identifier: Apache-2.0
//! Assembly constraints and configurations over the committed `M*` specimens.
//!
//! Each specimen places the parts `P01a` (a box of 20 x 30 x 10 mm, z 0..10),
//! `P03a` (the same box with a hole of 5 mm diameter), or `P16a` (a pin of
//! 2.5 mm radius and 20 mm height). The expected boxes are the placements that
//! the builder recorded from the Alibre solver, in millimetres.

use cadmpeg_ir::products::{JointOperands, OperandContainer, PairedJointKind};
use cadmpeg_ir::transform::Transform;

use super::assembly::{
    assembled_extent, assert_extent, assert_valid, count_loss, decode_with, named,
    occurrence_extent, twin_extent, Extent, Files, M01A, M02A, M02B, M03A, M03B, M04A, M04B, M05A,
};
use crate::loss::AlibreLossCode;

const M01A_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M01a.stp");
const M02A_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M02a.stp");
const M02B_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M02b.stp");
const M03A_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M03a.stp");
const M03B_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M03b.stp");
const M04A_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M04a.stp");
const M04B_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M04b.stp");
const M05A_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/M05a.stp");

/// The box of the occurrence `name` of the assembly `bytes`.
fn placed(bytes: &[u8], name: &str) -> Extent {
    let result = decode_with(bytes, &Files::corpus());
    occurrence_extent(result.ir(), &named(result.ir(), name).id).expect("the part has geometry")
}

fn assert_near(actual: Extent, expected: Extent, tolerance: f64, what: &str) {
    for axis in 0..3 {
        assert!(
            (actual.0[axis] - expected.0[axis]).abs() <= tolerance
                && (actual.1[axis] - expected.1[axis]).abs() <= tolerance,
            "{what}: {actual:?}, expected {expected:?}"
        );
    }
}

#[test]
fn the_solved_placements_are_the_ones_the_solver_recorded() {
    let top = |low: f64| ([-10.0, -15.0, low], [10.0, 15.0, low + 10.0]);
    assert_extent(placed(M01A, "P01a<2>"), top(10.0), "M01a");
    assert_extent(placed(M03A, "P01a<2>"), top(17.5), "M03a");
    assert_extent(placed(M03B, "P01a<2>"), top(30.0), "M03b");
    assert_extent(placed(M05A, "P01a<2>"), top(10.0), "M05a");
    let pin = ([-2.5, -2.5, 10.0], [2.5, 2.5, 30.0]);
    assert_extent(placed(M02A, "P16a<1>"), pin, "M02a");
    assert_extent(placed(M02B, "P16a<1>"), pin, "M02b");
    // The builder rounded the turned boxes to two places.
    assert_near(
        placed(M04A, "P01a<2>"),
        ([50.0, -12.99, -6.16], [70.0, 17.99, 17.5]),
        0.01,
        "M04a",
    );
    assert_near(
        placed(M04B, "P01a<2>"),
        ([50.0, -7.5, -7.99], [70.0, 16.16, 22.99]),
        0.01,
        "M04b",
    );
}

#[test]
fn the_assembled_parts_match_the_step_exports() {
    for (name, bytes, twin) in [
        ("M01a", M01A, M01A_TWIN),
        ("M02a", M02A, M02A_TWIN),
        ("M02b", M02B, M02B_TWIN),
        ("M03a", M03A, M03A_TWIN),
        ("M03b", M03B, M03B_TWIN),
        ("M04a", M04A, M04A_TWIN),
        ("M04b", M04B, M04B_TWIN),
        ("M05a", M05A, M05A_TWIN),
    ] {
        let result = decode_with(bytes, &Files::corpus());
        assert_extent(
            assembled_extent(result.ir(), |_| true),
            twin_extent(twin, |_| true),
            name,
        );
    }
}

#[test]
fn a_concentric_constraint_on_datum_axes_is_an_axis_coincidence() {
    let result = decode_with(M02A, &Files::corpus());
    assert_valid(&result, "M02a");
    let ir = result.ir();
    let pairs = ir
        .model
        .assembly_joints
        .iter()
        .filter(|joint| matches!(joint.operands(), JointOperands::Pair { .. }))
        .collect::<Vec<_>>();
    let [joint] = pairs.as_slice() else {
        panic!("one paired joint, found {pairs:?}");
    };
    let JointOperands::Pair {
        kind, connectors, ..
    } = joint.operands()
    else {
        panic!("a paired joint");
    };
    assert!(matches!(kind, PairedJointKind::AxisCoincidence {}));
    // The first operand is the pin, the second the plate; both name the
    // datum Z axis of their part, which is the z axis of the part frame.
    for (connector, name, guid) in [
        (
            &connectors[0],
            "P16a<1>",
            "3922767D-C201-427B-AD5C-9C63204D57C0",
        ),
        (
            &connectors[1],
            "P03a<1>",
            "EFC680D6-9B81-4703-AD01-2D39AC346F21",
        ),
    ] {
        let OperandContainer::Occurrence { occurrence, .. } = &connector.operand.container else {
            panic!("an operand of an occurrence");
        };
        assert_eq!(*occurrence, named(ir, name).id);
        assert_eq!(connector.operand.subelements, [guid]);
        assert_eq!(connector.frame, Transform::identity());
    }
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintUnresolved),
        0
    );
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintFieldUnmapped),
        1
    );
}

/// The unresolved-constraint loss of a decode of `bytes`, which holds the
/// grounded joint of the anchored occurrence and no other joint.
fn unresolved(bytes: &[u8], name: &str) -> String {
    let result = decode_with(bytes, &Files::corpus());
    assert_valid(&result, name);
    let joints = &result.ir().model.assembly_joints;
    assert!(
        joints
            .iter()
            .all(|joint| matches!(joint.operands(), JointOperands::Grounded { .. })),
        "{name}: {joints:?}"
    );
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == AlibreLossCode::AssemblyConstraintUnresolved.kind())
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{name}: {losses:?}");
    losses[0].clone()
}

#[test]
fn constraints_on_faces_and_edges_are_reported_with_their_signatures() {
    let mate = unresolved(M01A, "M01a");
    assert!(
        mate.starts_with("1 of 1 constraint(s) state no joint: #110 \"Mate\" (coincident)"),
        "{mate}"
    );
    for signature in ["[{512,0,1,0,3,FF}]", "[{512,0,1,0,3,BF}]"] {
        assert!(mate.contains(signature), "{signature}: {mate}");
    }
    assert!(mate.contains("names a face or an edge"), "{mate}");

    let insert = unresolved(M02B, "M02b");
    for text in [
        "2 of 2 constraint(s) state no joint",
        "#116 \"InsertMate\" (coincident)",
        "#117 \"InsertAxis\" (concentric)",
        "[{512,0,1,0,3,LF,1}]",
        "[{512,0,2,0,3,LF,65537}]",
    ] {
        assert!(insert.contains(text), "{text}: {insert}");
    }
    for (bytes, name, text) in [
        (M03A, "M03a", "(distance 7.5 mm)"),
        (M03B, "M03b", "(distance 20 mm)"),
        (M04A, "M04a", "(angle 0.523598775598299 rad)"),
        (M04B, "M04b", "(angle 1.0471975511966 rad)"),
        (M05A, "M05a", "(coincident)"),
    ] {
        let message = unresolved(bytes, name);
        assert!(message.contains(text), "{name}: {text}: {message}");
    }
}

#[test]
fn an_angle_has_no_joint_family() {
    let message = unresolved(M04A, "M04a");
    assert!(message.contains("no joint family"), "{message}");
}

#[test]
fn a_second_configuration_is_a_design_configuration_of_the_root() {
    let result = decode_with(M05A, &Files::corpus());
    assert_valid(&result, "M05a");
    let ir = result.ir();
    let names = ir
        .design
        .configurations
        .iter()
        .map(|configuration| configuration.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Config<1>", "Alt"]);
    let positions = ir
        .design
        .configurations
        .iter()
        .map(|configuration| configuration.position)
        .collect::<Vec<_>>();
    assert_eq!(positions, [Some(0), Some(1)]);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("one scope, found {:?}", ir.design.scopes);
    };
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root definition");
    assert_eq!(scope.definition, root.id);
    assert_eq!(
        scope.active_configuration.as_ref(),
        Some(&ir.design.configurations[0].id)
    );
    // The second configuration states the same suppressed and hidden state.
    assert!(ir
        .design
        .configurations
        .iter()
        .all(|configuration| configuration.overrides.occurrences.is_empty()));
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConfigurationUnmapped),
        0
    );
}

#[test]
fn an_assembly_with_one_configuration_states_no_design() {
    let result = decode_with(M01A, &Files::corpus());
    assert!(result.ir().design.configurations.is_empty());
    assert!(result.ir().design.scopes.is_empty());
}
