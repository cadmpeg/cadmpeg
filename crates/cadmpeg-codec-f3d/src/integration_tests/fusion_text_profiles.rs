// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of an Extrude that picks one of two Sketch texts.

use cadmpeg_ir::design::selection::PickTarget;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{picks, sole_operation, wire};
use crate::test_support::native_fixture::f3d_native;

const NO_FLIP: &[u8] = include_bytes!("../../../../corpus/f3d/extrude_one_of_two_texts.f3d");
const HORIZONTAL_FLIP: &[u8] =
    include_bytes!("../../../../corpus/f3d/extrude_horizontally_flipped_text.f3d");
const VERTICAL_FLIP: &[u8] =
    include_bytes!("../../../../corpus/f3d/extrude_vertically_flipped_text.f3d");
const BOTH_FLIPS: &[u8] = include_bytes!("../../../../corpus/f3d/extrude_flipped_text.f3d");

fn extruded_text(
    bytes: &'static [u8],
) -> (
    PickTarget,
    Vec<cadmpeg_f3d_native::records::sketch_geometry::SketchText>,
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
    let (target, texts, unresolved) = extruded_text(NO_FLIP);
    let PickTarget::SketchEntity(picked) = target else {
        panic!("expected a sketch entity: {target:?}");
    };
    let ir = wire(super::corpus_decode(NO_FLIP).ir());
    let entity =
        cadmpeg_test_support::wire::row(&ir["design"]["sketch_entities"], "id", picked.as_str());
    let text = texts
        .iter()
        .find(|text| entity["native_ref"] == text.id.as_str())
        .expect("the text of the picked entity");
    assert_eq!(text.text, "CD");
    assert!(unresolved.is_empty(), "{unresolved:?}");
}

#[test]
fn an_extrude_of_a_flipped_text_picks_the_text_with_its_mirror() {
    for (bytes, mirror) in [
        (HORIZONTAL_FLIP, "horizontal"),
        (VERTICAL_FLIP, "vertical"),
        (BOTH_FLIPS, "both"),
    ] {
        let (target, texts, unresolved) = extruded_text(bytes);
        let PickTarget::SketchEntity(picked) = target else {
            panic!("expected a sketch entity: {target:?}");
        };
        let result = super::corpus_decode(bytes);
        let ir = wire(result.ir());
        let entity = cadmpeg_test_support::wire::row(
            &ir["design"]["sketch_entities"],
            "id",
            picked.as_str(),
        );
        let text = texts
            .iter()
            .find(|text| entity["native_ref"] == text.id.as_str())
            .expect("the text of the picked entity");
        assert_eq!(text.text, "CD");
        let content = &entity["definition"]["value"]["form"]["value"]["text"];
        assert_eq!(content["mirror"], mirror, "{content}");
        assert_eq!(content["horizontal"]["kind"], "start", "{content}");
        assert_eq!(content["vertical"]["kind"], "end", "{content}");
        assert!(unresolved.is_empty(), "{unresolved:?}");
        let native = F3dLossCode::DesignSketchEntityNative.kind();
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != native));
    }
}

fn flip_flags(text: &cadmpeg_f3d_native::records::sketch_geometry::SketchText) -> ([u8; 3], u8) {
    const MARKED_REFERENCE: usize = 11;
    let raw: &[u8] = text.raw_bytes.as_ref();
    let units = text.text.encode_utf16().collect::<Vec<_>>();
    let mut content = u32::try_from(units.len()).unwrap().to_le_bytes().to_vec();
    content.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    let at = raw
        .windows(content.len())
        .position(|window| window == content)
        .expect("the text string");
    let vertical = at + content.len() + MARKED_REFERENCE;
    assert_eq!(raw[at - 7..at - 3], 1_u32.to_le_bytes(), "left alignment");
    assert_eq!(
        raw[vertical..vertical + 4],
        1_u32.to_le_bytes(),
        "top alignment"
    );
    assert_eq!(
        raw[vertical + 5..vertical + 9],
        text.font_weight.to_le_bytes()
    );
    (raw[at - 3..at].try_into().unwrap(), raw[vertical + 4])
}

#[test]
fn each_flip_of_a_text_sets_its_own_flag_byte() {
    for (bytes, horizontal, vertical) in [
        (NO_FLIP, 0, 0),
        (HORIZONTAL_FLIP, 1, 0),
        (VERTICAL_FLIP, 0, 1),
        (BOTH_FLIPS, 1, 1),
    ] {
        let (_, texts, _) = extruded_text(bytes);
        assert_eq!(texts.len(), 2);
        for text in &texts {
            assert_eq!(
                flip_flags(text),
                ([horizontal, 0, 0], vertical),
                "{}",
                text.text
            );
        }
    }
}
