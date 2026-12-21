// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a box with an appearance on one face.

use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::topology::Color;

use super::decode;

/// The colours of the body and of the face appearance, then those that the
/// body and the painted face show.
fn colors(bytes: &[u8]) -> ([Color; 2], [Color; 2]) {
    let result = decode(bytes.to_vec());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = result.ir();
    let bound = |face: bool| {
        let colors = ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(binding.target.entity, AttributeTarget::Face(_)) == face)
            .map(|binding| {
                ir.model
                    .appearances
                    .iter()
                    .find(|appearance| appearance.id == binding.appearance)
                    .and_then(|appearance| appearance.base_color)
                    .expect("an appearance with a base colour")
            })
            .collect::<Vec<_>>();
        let [color] = colors.as_slice() else {
            panic!("one binding: {colors:?}")
        };
        *color
    };
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body")
    };
    let painted = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| face.color)
        .collect::<Vec<_>>();
    let [face] = painted.as_slice() else {
        panic!("one painted face: {painted:?}")
    };
    (
        [bound(false), bound(true)],
        [body.color.expect("a body colour"), *face],
    )
}

/// The steel body stays grey, and the red face shows red.
#[test]
fn a_painted_face_leaves_the_appearance_of_its_body() {
    let (bound, shown) = colors(include_bytes!("../../../../corpus/f3d/appearance_face.f3d"));
    assert_eq!(bound, shown);
    let [body, face] = bound;
    assert!(body.r() == body.g() && body.g() == body.b(), "{body:?}");
    assert!(face.r() > 2.0 * face.b(), "{face:?}");
}

/// The red body keeps its appearance beside a blue face.
#[test]
fn a_painted_face_leaves_the_override_of_its_body() {
    let (bound, shown) = colors(include_bytes!(
        "../../../../corpus/f3d/appearance_body_and_face.f3d"
    ));
    assert_eq!(bound, shown);
    let [body, face] = bound;
    assert!(body.r() > 2.0 * body.b(), "{body:?}");
    assert!(face.b() > 2.0 * face.r(), "{face:?}");
}
