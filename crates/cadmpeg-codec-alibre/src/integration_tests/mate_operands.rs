// SPDX-License-Identifier: Apache-2.0
//! The elements that the operands of a constraint name, over committed files
//! whose signatures the tests replace.
//!
//! The public assemblies name origin datums and faces of planes and cylinders
//! only. Each other element here is a record that a committed part holds, put
//! in the place of the signature of a committed constraint.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::feature::FeatureOperation;

use super::assembly::{assert_valid, count_loss, decode_with, swap, Files, M02A, M02B, P16A};
use crate::container::AlibreContainer;
use crate::loss::AlibreLossCode;

const CONE: &[u8] = include_bytes!("../../../../corpus/alibre/cone.AD_PRT");

/// The lateral face of the pin `P16a`, the first operand of the concentric
/// mate of `M02b`.
const PIN_WALL: &str = "[{512,0,1,0,3,LF,1}]";
/// The datum Z axes of the pin and of the plate, the operands of the
/// concentric mate of `M02a`.
const PIN_AXIS: &str = "3922767D-C201-427B-AD5C-9C63204D57C0";
const PLATE_AXIS: &str = "EFC680D6-9B81-4703-AD01-2D39AC346F21";

/// The document GUID of a committed file.
pub(super) fn document(bytes: &[u8]) -> String {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let container = AlibreContainer::open(&ctx, root).unwrap();
    let guid = container.document_guid(&ctx);
    ctx.finish_session().unwrap();
    guid.expect("a document GUID")
}

/// The number of joints, and the one loss of the constraints that state none,
/// of the assembly `bytes`.
fn refusal(bytes: &[u8], files: &Files, what: &str) -> (usize, String) {
    let result = decode_with(bytes, files);
    assert_valid(&result, what);
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)))
        .count();
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintUnresolved),
        1,
        "{what}"
    );
    let losses = cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &AlibreLossCode::AssemblyConstraintUnresolved.kind(),
    );
    (joints, losses[0].to_owned())
}

#[test]
fn a_mate_on_a_cone_states_no_joint_and_names_the_cone() {
    // The cone part stands in for the pin, under the document GUID of the pin.
    let cone = swap(CONE, &document(CONE), &document(P16A));
    let files = Files::corpus().replacing("P16a.AD_PRT", cone);
    let assembly = swap(M02B, PIN_WALL, "[{512,0,1,0,5,LF,2}]");
    let (_, loss) = refusal(&assembly, &files, "cone");
    assert!(
        loss.contains("the face record [{512,0,1,0,5,LF,2}] names a face of P16a on a cone"),
        "{loss}"
    );
}

#[test]
fn a_mate_on_an_edge_states_no_joint_and_names_the_edge() {
    let assembly = swap(M02B, PIN_WALL, "[{513,0,0[#0][#12]}]");
    let (joints, loss) = refusal(&assembly, &Files::corpus(), "edge");
    // The other constraint of the insert keeps its joint.
    assert_eq!(joints, 1);
    assert!(loss.starts_with("1 of 2 constraint(s)"), "{loss}");
    assert!(loss.contains("names an edge of P16a"), "{loss}");
}

#[test]
fn a_mate_on_a_fillet_face_states_no_joint_and_names_the_fillet_face() {
    let assembly = swap(M02A, PLATE_AXIS, "[{512,0,2,0,7,F[{513,0,0[#0][#2]}]}]");
    let (joints, loss) = refusal(&assembly, &Files::corpus(), "fillet face");
    assert_eq!(joints, 0);
    assert!(loss.contains("names a fillet face of P03a"), "{loss}");
}

#[test]
fn a_concentric_mate_on_a_datum_that_is_no_axis_names_its_kind() {
    // The origin point and an origin plane of the pin, for its Z axis.
    for (datum, words) in [
        (
            "76DB99F7-A2D4-4FF2-9868-E33FF2AE4CFA",
            "names a point of P16a",
        ),
        (
            "BC7C64FE-3310-43B6-ABD0-4AA4BE07B9D1",
            "names a plane of P16a",
        ),
    ] {
        let assembly = swap(M02A, PIN_AXIS, datum);
        let (joints, loss) = refusal(&assembly, &Files::corpus(), words);
        assert_eq!(joints, 0, "{words}");
        assert!(
            loss.contains(&format!(
                "{datum} {words}, where the mate needs one of the kind axis"
            )),
            "{loss}"
        );
    }
}
