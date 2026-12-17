// SPDX-License-Identifier: Apache-2.0
//! Assembly constraints and configurations over the committed `M*` specimens.
//!
//! Each specimen places the parts `P01a` (a box of 20 x 30 x 10 mm, z 0..10),
//! `P03a` (the same box with a hole of 5 mm diameter), or `P16a` (a pin of
//! 2.5 mm radius and 20 mm height). The expected boxes are the placements that
//! the builder recorded from the Alibre solver, in millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::selection::{
    OrderedSelection, PickContext, PickTarget, Picked, Picks, StepRef,
};

use super::assembly::{
    assembled_extent, assert_extent, assert_valid, count_loss, decode_with, named,
    occurrence_extent, swap, twin_extent, Extent, Files, ASM_REPEAT, M01A, M02A, M02B, M03A, M03B,
    M04A, M04B, M05A, P01A,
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
    let pairs = joints(&result);
    let [joint] = pairs.as_slice() else {
        panic!("one joint, found {pairs:?}");
    };
    assert_eq!(joint.kind, JointKind::Concentric);
    assert_eq!(joint.alignment, None);
    // The first operand is the pin, the second the plate; both name the
    // datum Z axis of their part, which is the z axis of the part frame.
    for (connector, name, guid) in [
        (
            &joint.connectors[0],
            "P16a<1>",
            "3922767D-C201-427B-AD5C-9C63204D57C0",
        ),
        (
            &joint.connectors[1],
            "P03a<1>",
            "EFC680D6-9B81-4703-AD01-2D39AC346F21",
        ),
    ] {
        let JointConnector::Axis(axis) = connector else {
            panic!("an axis connector, found {connector:?}");
        };
        check(&result, connector, name, guid);
        let value = axis.resolved.as_ref().expect("the axis value");
        let origin = value.origin.get();
        near([origin.x, origin.y, origin.z], [0.0, 0.0, 0.0], guid);
        let direction = value.direction.as_raw();
        near(
            [direction.x, direction.y, direction.z],
            [0.0, 0.0, 1.0],
            guid,
        );
        assert_eq!(
            pick(connector).context.as_ref(),
            Some(&occurrence_path(ir, name))
        );
    }
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintUnresolved),
        0
    );
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintFieldUnmapped),
        0
    );
}

/// The joints of a decode, in the order of the feature ids.
fn joints(result: &DecodeResult) -> Vec<&Joint> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&**joint),
            _ => None,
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

/// The selection that a connector picks through.
fn selection(connector: &JointConnector) -> &OrderedSelection {
    fn first<K: ConstructionKind>(construction: &Construction<K>) -> &OrderedSelection {
        let Some(InputReference::Picks(selection)) = construction
            .inputs
            .first()
            .and_then(|input| input.reference.as_ref())
        else {
            panic!("a construction on a selection");
        };
        selection
    }
    match connector {
        JointConnector::Entity(selection) => selection,
        JointConnector::Axis(axis) => first(axis),
        JointConnector::Plane(plane) => first(plane),
        other => panic!("a connector on picks, found {other:?}"),
    }
}

/// The one pick of a connector.
fn pick(connector: &JointConnector) -> &Picked {
    let Picks::Named(members) = &selection(connector).picks else {
        panic!("named picks");
    };
    let [pick] = members.as_slice() else {
        panic!("one pick, found {members:?}");
    };
    pick
}

/// The path of the occurrence `name` as a pick context.
fn occurrence_path(ir: &cadmpeg_ir::CadIr, name: &str) -> PickContext {
    PickContext::Occurrence(cadmpeg_ir::design::selection::OccurrencePath(vec![
        cadmpeg_ir::design::selection::PathStep {
            occurrence: StepRef::Occurrence(named(ir, name).id.clone()),
            configuration: None,
        },
    ]))
}

fn near(actual: [f64; 3], expected: [f64; 3], what: &str) {
    assert!(
        (0..3).all(|axis| (actual[axis] - expected[axis]).abs() < 1e-6),
        "{what}: {actual:?}, expected {expected:?}"
    );
}

/// An operand of a joint: the occurrence it picks in and its native element.
fn check(result: &DecodeResult, connector: &JointConnector, occurrence: &str, element: &str) {
    let pick = pick(connector);
    assert_eq!(
        pick.context.as_ref(),
        Some(&occurrence_path(result.ir(), occurrence)),
        "{element}"
    );
    let native = pick.native.as_ref().expect("a native name");
    assert_eq!(
        native.value,
        NativeNameValue::Text(NonBlankString::new(element).unwrap()),
        "{element}"
    );
}

/// The one paired joint of a decode of `bytes` with `files`, and no loss for
/// a constraint that states no joint.
fn single(bytes: &[u8], name: &str) -> DecodeResult {
    let result = decode_with(bytes, &Files::corpus());
    assert_valid(&result, name);
    assert_eq!(joints(&result).len(), 1, "{name}");
    assert_eq!(unresolved(&result), Vec::<String>::new(), "{name}");
    result
}

const FRONT: &str = "[{512,0,1,0,3,FF}]";
const BACK: &str = "[{512,0,1,0,3,BF}]";

/// The face pick of a connector that names `element` of the occurrence `name`:
/// the entity pick of the name that the part states for the face.
fn check_face(result: &DecodeResult, connector: &JointConnector, name: &str, element: &str) {
    check(result, connector, name, element);
    assert!(matches!(connector, JointConnector::Entity(_)), "{element}");
    assert!(
        matches!(pick(connector).target, PickTarget::Entity(_)),
        "{element}: {:?}",
        pick(connector).target
    );
}

#[test]
fn a_coincident_constraint_on_faces_is_a_coincident_joint_of_opposed_normals() {
    // The front face is the face the sketch started on, with its outward
    // normal down, and the back face the end of the extrusion, with it up.
    for (bytes, name) in [(M01A, "M01a"), (M05A, "M05a")] {
        let result = single(bytes, name);
        let [joint] = joints(&result)[..] else {
            panic!("one joint");
        };
        assert_eq!(joint.kind, JointKind::Coincident { offset: None }, "{name}");
        assert_eq!(joint.alignment, Some(Alignment::Opposed), "{name}");
        check_face(&result, &joint.connectors[0], "P01a<2>", FRONT);
        check_face(&result, &joint.connectors[1], "P01a<1>", BACK);
    }
}

#[test]
fn a_distance_constraint_on_faces_states_the_signed_separation() {
    for (bytes, name, distance) in [(M03A, "M03a", 7.5), (M03B, "M03b", 20.0)] {
        let result = single(bytes, name);
        let [joint] = joints(&result)[..] else {
            panic!("one joint");
        };
        let JointKind::Coincident {
            offset: Some(Dimension::Literal(offset)),
        } = &joint.kind
        else {
            panic!("{name}: {:?}", joint.kind);
        };
        assert_eq!(joint.alignment, Some(Alignment::Opposed), "{name}");
        assert!((offset.get() - distance).abs() < 1e-9, "{name}: {offset:?}");
        check_face(&result, &joint.connectors[0], "P01a<2>", FRONT);
        check_face(&result, &joint.connectors[1], "P01a<1>", BACK);
    }
}

#[test]
fn an_angle_constraint_on_faces_is_the_angle_between_their_outward_normals() {
    for (bytes, name, angle) in [
        (M04A, "M04a", std::f64::consts::FRAC_PI_6),
        (M04B, "M04b", std::f64::consts::FRAC_PI_3),
    ] {
        let result = single(bytes, name);
        let [joint] = joints(&result)[..] else {
            panic!("one joint");
        };
        let JointKind::Angle {
            angle: Some(Dimension::Literal(stated)),
            limits: None,
        } = &joint.kind
        else {
            panic!("{name}: {:?}", joint.kind);
        };
        assert!((stated.get() - angle).abs() < 1e-9, "{name}: {stated:?}");
        assert_eq!(joint.alignment, None, "{name}");
        for connector in &joint.connectors {
            assert_eq!(
                pick(connector).native.as_ref().map(|native| &native.value),
                Some(&NativeNameValue::Text(NonBlankString::new(BACK).unwrap())),
                "{name}"
            );
        }
    }
}

#[test]
fn an_insert_is_a_coincident_joint_and_a_concentric_joint_of_two_faces() {
    let result = decode_with(M02B, &Files::corpus());
    assert_valid(&result, "M02b");
    assert_eq!(unresolved(&result), Vec::<String>::new());
    let all = joints(&result);
    let [plane] = all
        .iter()
        .filter(|joint| matches!(joint.kind, JointKind::Coincident { .. }))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one coincident joint, found {all:?}");
    };
    let [axis] = all
        .iter()
        .filter(|joint| matches!(joint.kind, JointKind::Concentric))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one concentric joint, found {all:?}");
    };
    assert_eq!(all.len(), 2);
    assert_eq!(plane.kind, JointKind::Coincident { offset: None });
    assert_eq!(plane.alignment, Some(Alignment::Opposed));
    // The pin stands on the end of the plate: its front face, which points
    // down, lies on the back face of the plate, which points up.
    check_face(&result, &plane.connectors[0], "P16a<1>", FRONT);
    check_face(&result, &plane.connectors[1], "P03a<1>", BACK);
    // The lateral face of the pin and the wall of the hole share an axis.
    check_face(
        &result,
        &axis.connectors[0],
        "P16a<1>",
        "[{512,0,1,0,3,LF,1}]",
    );
    check_face(
        &result,
        &axis.connectors[1],
        "P03a<1>",
        "[{512,0,2,0,3,LF,65537}]",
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
        assert!(joints(&result).is_empty(), "{why}");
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
    assert_eq!(joints(&result).len(), 1);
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
    assert!(joints(&result).is_empty());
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
    assert!(joints(&result).is_empty());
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
fn an_assembly_with_one_configuration_states_no_design_configuration() {
    let result = decode_with(M01A, &Files::corpus());
    assert!(result.ir().design.configurations.is_empty());
    // The scope holds the group of the joint features and no configuration.
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("one scope, found {:?}", result.ir().design.scopes);
    };
    assert_eq!(scope.active_configuration, None);
    assert_eq!(scope.roots.len(), 1);
    // An assembly with no constraint, no anchored inclusion, and one
    // configuration has no scope at all.
    let bare = decode_with(ASM_REPEAT, &Files::corpus());
    assert!(bare.ir().design.scopes.is_empty());
}

#[test]
fn mapped_mate_keeps_its_native_logicals() {
    use cadmpeg_ir::design::options::NativeOption;

    let result = decode_with(M01A, &Files::corpus());
    let pairs = joints(&result);
    let [joint] = pairs.as_slice() else {
        panic!("expected one coincident joint");
    };
    assert_eq!(
        joint.native_options[&cadmpeg_ir::codec_name!("alibre:mate-logicals")],
        NativeOption::List(
            [false, true, false, false, false]
                .into_iter()
                .map(|flag| NativeOption::Bool(Dimension::Literal(flag)))
                .collect()
        )
    );
    assert_eq!(joint.kind, JointKind::Coincident { offset: None });
    assert_valid(&result, "M01a");
}

#[test]
fn a_concentric_mate_without_readable_placements_stays_unresolved() {
    let patched = swap(
        M02A,
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
        "XARTESIAN_TRANSFORMATION_OPERATOR_3D",
    );
    assert_ne!(patched, M02A);
    let result = decode_with(&patched, &Files::corpus());
    assert!(joints(&result).is_empty());
    let losses = unresolved(&result);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("no rigid placement to state the axes in"));
}

/// The logicals at attributes 3 to 6 and 8 that a joint retains, as `T` and
/// `F` in order.
fn retained_logicals(joint: &Joint) -> String {
    use cadmpeg_ir::design::options::NativeOption;

    let NativeOption::List(flags) =
        &joint.native_options[&cadmpeg_ir::codec_name!("alibre:mate-logicals")]
    else {
        panic!("a list of logicals");
    };
    flags
        .iter()
        .map(|flag| match flag {
            NativeOption::Bool(Dimension::Literal(true)) => 'T',
            NativeOption::Bool(Dimension::Literal(false)) => 'F',
            other => panic!("a logical, found {other:?}"),
        })
        .collect()
}

/// Each specimen is saved with one constraint (two for the Insert), made as
/// the recipe states: a Mate of two faces (the opposed sense), an Align of
/// two axes (the aligned sense), an offset Mate, or an Angle. The sense of
/// the mate is the logical at attribute 3, and the other logicals, the
/// integers of the operands, and the attributes after the value are the
/// values of the class, so no field is unmapped.
#[test]
fn the_sense_of_a_mate_is_the_logical_at_attribute_3() {
    let opposed = || ("FTFFF", Some(Alignment::Opposed));
    let axes = || ("TTTFT", None);
    let angle = || ("TTFFF", None);
    for (bytes, name, expected) in [
        (M01A, "M01a", vec![opposed()]),
        (M02A, "M02a", vec![axes()]),
        (M02B, "M02b", vec![opposed(), axes()]),
        (M03A, "M03a", vec![opposed()]),
        (M03B, "M03b", vec![opposed()]),
        (M04A, "M04a", vec![angle()]),
        (M04B, "M04b", vec![angle()]),
        (M05A, "M05a", vec![opposed()]),
    ] {
        let result = decode_with(bytes, &Files::corpus());
        assert_valid(&result, name);
        assert_eq!(unresolved(&result), Vec::<String>::new(), "{name}");
        let found = joints(&result)
            .iter()
            .map(|joint| (retained_logicals(joint), joint.alignment.clone()))
            .collect::<Vec<_>>();
        let expected = expected
            .iter()
            .map(|(logicals, alignment)| ((*logicals).to_owned(), alignment.clone()))
            .collect::<Vec<_>>();
        assert_eq!(found, expected, "{name}");
        assert_eq!(
            count_loss(&result, AlibreLossCode::AssemblyConstraintFieldUnmapped),
            0,
            "{name}"
        );
    }
}
