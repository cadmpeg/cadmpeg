// SPDX-License-Identifier: Apache-2.0
//! Assembly constraints and configurations over the committed `M*` specimens.
//!
//! Each specimen places the parts `P01a` (a box of 20 x 30 x 10 mm, z 0..10),
//! `P03a` (the same box with a hole of 5 mm diameter), or `P16a` (a pin of
//! 2.5 mm radius and 20 mm height). The expected boxes are the placements that
//! the builder recorded from the Alibre solver, in millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::{
    JointConnector, JointOperands, OperandContainer, PairedJointKind, PlaneSense,
};
use cadmpeg_ir::transform::Transform;

use super::assembly::{
    assembled_extent, assert_extent, assert_valid, count_loss, decode_with, named,
    occurrence_extent, swap, twin_extent, Extent, Files, M01A, M02A, M02B, M03A, M03B, M04A, M04B,
    M05A, P01A,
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

/// A paired joint: its kind and the two connectors.
type Pair<'a> = (&'a PairedJointKind, &'a [JointConnector; 2]);

/// The paired joints of a decode, in the order of the constraints.
fn pairs(result: &DecodeResult) -> Vec<Pair<'_>> {
    result
        .ir()
        .model
        .assembly_joints
        .iter()
        .filter_map(|joint| {
            let JointOperands::Pair {
                kind, connectors, ..
            } = joint.operands()
            else {
                return None;
            };
            Some((kind, &**connectors))
        })
        .collect()
}

/// The unresolved-constraint losses of a decode.
fn unresolved(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == AlibreLossCode::AssemblyConstraintUnresolved.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

fn near(actual: [f64; 3], expected: [f64; 3], what: &str) {
    assert!(
        (0..3).all(|axis| (actual[axis] - expected[axis]).abs() < 1e-6),
        "{what}: {actual:?}, expected {expected:?}"
    );
}

/// An operand of a joint: the occurrence it names, its native element, the
/// origin and the z axis of its connector frame in the frame of the part.
fn check(
    result: &DecodeResult,
    connector: &JointConnector,
    occurrence: &str,
    element: &str,
    origin: [f64; 3],
    z: [f64; 3],
) {
    let OperandContainer::Occurrence {
        occurrence: owner, ..
    } = &connector.operand.container
    else {
        panic!("an operand of an occurrence");
    };
    assert_eq!(*owner, named(result.ir(), occurrence).id, "{element}");
    assert_eq!(connector.operand.subelements, [element]);
    let rows = connector.frame.affine_rows();
    near([rows[0][3], rows[1][3], rows[2][3]], origin, element);
    near([rows[0][2], rows[1][2], rows[2][2]], z, element);
}

/// The one paired joint of a decode of `bytes` with `files`, and no loss for
/// a constraint that states no joint.
fn single(bytes: &[u8], name: &str) -> DecodeResult {
    let result = decode_with(bytes, &Files::corpus());
    assert_valid(&result, name);
    assert_eq!(pairs(&result).len(), 1, "{name}");
    assert_eq!(unresolved(&result), Vec::<String>::new(), "{name}");
    result
}

const FRONT: &str = "[{512,0,1,0,3,FF}]";
const BACK: &str = "[{512,0,1,0,3,BF}]";

#[test]
fn a_coincident_constraint_on_faces_is_a_plane_coincidence_of_their_outward_normals() {
    // The front face is the face the sketch started on, with its outward
    // normal down, and the back face the end of the extrusion, with it up.
    for (bytes, name) in [(M01A, "M01a"), (M05A, "M05a")] {
        let result = single(bytes, name);
        let [(kind, connectors)] = pairs(&result)[..] else {
            panic!("one joint");
        };
        assert_eq!(
            *kind,
            PairedJointKind::PlaneCoincidence {
                sense: PlaneSense::Opposed,
                offset: None
            },
            "{name}"
        );
        check(
            &result,
            &connectors[0],
            "P01a<2>",
            FRONT,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
        );
        check(
            &result,
            &connectors[1],
            "P01a<1>",
            BACK,
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 1.0],
        );
    }
}

#[test]
fn a_distance_constraint_on_faces_states_the_signed_separation() {
    for (bytes, name, distance) in [(M03A, "M03a", 7.5), (M03B, "M03b", 20.0)] {
        let result = single(bytes, name);
        let [(kind, connectors)] = pairs(&result)[..] else {
            panic!("one joint");
        };
        let PairedJointKind::PlaneCoincidence { sense, offset } = kind else {
            panic!("{name}: {kind:?}");
        };
        assert_eq!(*sense, PlaneSense::Opposed, "{name}");
        assert!(
            (offset.expect("an offset").get() - distance).abs() < 1e-9,
            "{name}: {offset:?}"
        );
        assert_eq!(connectors[0].operand.subelements, [FRONT], "{name}");
        assert_eq!(connectors[1].operand.subelements, [BACK], "{name}");
    }
}

#[test]
fn an_angle_constraint_on_faces_is_the_angle_between_their_outward_normals() {
    for (bytes, name, angle) in [
        (M04A, "M04a", std::f64::consts::FRAC_PI_6),
        (M04B, "M04b", std::f64::consts::FRAC_PI_3),
    ] {
        let result = single(bytes, name);
        let [(kind, connectors)] = pairs(&result)[..] else {
            panic!("one joint");
        };
        let PairedJointKind::Angle { angle: stated } = kind else {
            panic!("{name}: {kind:?}");
        };
        assert!(
            (stated.expect("an angle").get() - angle).abs() < 1e-9,
            "{name}: {stated:?}"
        );
        for connector in connectors {
            assert_eq!(connector.operand.subelements, [BACK], "{name}");
            let rows = connector.frame.affine_rows();
            near([rows[0][2], rows[1][2], rows[2][2]], [0.0, 0.0, 1.0], name);
        }
    }
}

#[test]
fn an_insert_is_a_plane_coincidence_and_an_axis_coincidence_of_two_faces() {
    let result = decode_with(M02B, &Files::corpus());
    assert_valid(&result, "M02b");
    assert_eq!(unresolved(&result), Vec::<String>::new());
    let joints = pairs(&result);
    let [(plane, planes), (axis, axes)] = joints[..] else {
        panic!("two joints, found {joints:?}");
    };
    assert_eq!(
        *plane,
        PairedJointKind::PlaneCoincidence {
            sense: PlaneSense::Opposed,
            offset: None
        }
    );
    // The pin stands on the end of the plate: its front face, which points
    // down, lies on the back face of the plate, which points up.
    check(
        &result,
        &planes[0],
        "P16a<1>",
        FRONT,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
    );
    check(
        &result,
        &planes[1],
        "P03a<1>",
        BACK,
        [0.0, 0.0, 10.0],
        [0.0, 0.0, 1.0],
    );
    assert_eq!(*axis, PairedJointKind::AxisCoincidence {});
    // The lateral face of the pin and the wall of the hole share an axis.
    check(
        &result,
        &axes[0],
        "P16a<1>",
        "[{512,0,1,0,3,LF,1}]",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
    );
    check(
        &result,
        &axes[1],
        "P03a<1>",
        "[{512,0,2,0,3,LF,65537}]",
        [0.0, 0.0, 10.0],
        [0.0, 0.0, -1.0],
    );
}

/// Each patch of the text of a signature is a face record that the part does
/// not hold, and the constraint states no joint.
#[test]
fn a_signature_that_matches_no_face_record_of_the_part_states_no_joint() {
    for (to, why) in [
        // The state names another feature.
        ("[{512,0,9,0,3,FF}]", "state"),
        // The integer after the second zero is compared as stated.
        ("[{512,0,1,0,7,FF}]", "k"),
        // A code with a discriminator that the part does not hold.
        ("[{512,0,1,0,3,LF}]", "discriminator"),
    ] {
        let patched = swap(M01A, FRONT, to);
        let result = decode_with(&patched, &Files::corpus());
        assert_valid(&result, why);
        assert!(pairs(&result).is_empty(), "{why}");
        let losses = unresolved(&result);
        assert_eq!(losses.len(), 1, "{why}: {losses:?}");
        assert!(
            losses[0]
                .starts_with("1 of 1 constraint(s) state no joint: #110 \"Mate\" (coincident)"),
            "{why}: {}",
            losses[0]
        );
        assert!(
            losses[0].contains(&format!("the face record {to} names no face of P01a")),
            "{why}: {}",
            losses[0]
        );
    }
    // Only the discriminator that the part holds resolves.
    let patched = swap(M02B, "[{512,0,1,0,3,LF,1}]", "[{512,0,1,0,3,LF,9}]");
    let result = decode_with(&patched, &Files::corpus());
    assert_eq!(pairs(&result).len(), 1);
    let losses = unresolved(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("1 of 2 constraint(s) state no joint: #117 \"InsertAxis\""),
        "{}",
        losses[0]
    );
}

#[test]
fn two_face_records_of_one_name_name_no_face() {
    // The back face states the record of the front face, so the part names
    // neither and the mate of the two has no operand.
    let patched = swap(P01A, "#5{512,0,1,0,3,BF}", "#5{512,0,1,0,3,FF}");
    let files = Files::corpus().replacing("P01a.AD_PRT", patched);
    let result = decode_with(M01A, &files);
    assert_valid(&result, "M01a");
    assert!(pairs(&result).is_empty());
    let losses = unresolved(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("names no face of P01a"), "{}", losses[0]);
}

#[test]
fn a_face_record_of_another_state_than_its_face_names_no_face() {
    // The record of the front face states a state that its face does not
    // hold.
    let patched = swap(P01A, "#4{512,0,1,0,3,FF}", "#4{512,0,7,0,3,FF}");
    let files = Files::corpus().replacing("P01a.AD_PRT", patched);
    let result = decode_with(M01A, &files);
    assert!(pairs(&result).is_empty());
    assert_eq!(unresolved(&result).len(), 1);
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
        .map(|configuration| configuration.name.as_ref().map(NonBlankString::as_str))
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("Config<1>"), Some("Alt")]);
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
