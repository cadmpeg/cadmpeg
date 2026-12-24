// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of an Extrude that picks one of two Sketch texts.

use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{picks, rows, sole_operation, wire};
use crate::test_support::native_fixture::f3d_native;

/// The target of the one profile pick of the one Extrude, the text records of
/// the file, and the messages of the unresolved profile regions.
fn extruded_text(
    bytes: &'static [u8],
) -> (
    PickTarget,
    Vec<crate::records::sketch_geometry::SketchText>,
    Vec<String>,
) {
    let result = super::corpus_decode(bytes);
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let extrude = sole_operation(&ir, "extrude", losses);
    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick: {extrude}");
    };
    let target =
        cadmpeg_core::serde_erase::json::from_value(pick["target"].clone()).expect("a pick target");
    let code = F3dLossCode::FeatureProfileRegionUnresolved.kind();
    let unresolved = losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect();
    (target, f3d_native(result.ir()).sketch_texts, unresolved)
}

#[test]
fn an_extrude_of_one_of_two_texts_picks_that_text() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_one_of_two_texts.f3d");
    let (target, texts, unresolved) = extruded_text(bytes);
    let PickTarget::SketchEntity(picked) = target else {
        panic!("expected a sketch entity: {target:?}");
    };
    let ir = wire(super::corpus_decode(bytes).ir());
    let entity = rows(&ir["design"]["sketch_entities"])
        .iter()
        .find(|entity| entity["id"] == picked.as_str())
        .expect("the picked entity");
    let text = texts
        .iter()
        .find(|text| entity["native_ref"] == text.id.as_str())
        .expect("the text of the picked entity");
    assert_eq!(text.text, "CD");
    assert!(unresolved.is_empty(), "{unresolved:?}");
}

#[test]
fn an_extrude_of_a_flipped_text_names_the_text_in_its_loss() {
    let (target, texts, unresolved) = extruded_text(include_bytes!(
        "../../../../corpus/f3d/extrude_flipped_text.f3d"
    ));
    assert!(
        matches!(
            target,
            PickTarget::Native {
                within: Some(NativeOwner::Sketch(_))
            }
        ),
        "{target:?}"
    );
    let text = texts
        .iter()
        .find(|text| text.text == "CD")
        .expect("the picked text");
    let [message] = unresolved.as_slice() else {
        panic!("one unresolved profile: {unresolved:?}");
    };
    assert!(
        message.contains(&format!("names Sketch text record {},", text.record_index)),
        "{message}"
    );
}
