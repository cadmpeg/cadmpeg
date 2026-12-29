// SPDX-License-Identifier: Apache-2.0
//! Which faces get a binding from their own color.

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::ids::mint;

fn colors_of(ir: &CadIr, face: usize) -> Vec<Option<Color>> {
    let target = AppearanceTarget::Face(ir.geometry.faces[face].id.clone());
    ir.model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.target == target.clone().into())
        .map(|binding| {
            ir.model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .unwrap()
                .base_color
        })
        .collect()
}

#[test]
fn a_colored_face_without_a_binding_gets_one() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let blue = Color::from_rgba8(24, 48, 96, 255);
    let red = Color::from_rgba8(200, 16, 32, 255);
    ir.geometry.faces[0].color = Some(blue);
    ir.geometry.faces[1].color = Some(blue);
    ir.geometry.faces[2].color = Some(red);
    let rows = ir.model.appearances.len();

    super::bind(&mut ir);
    assert_eq!(colors_of(&ir, 0), [Some(blue)]);
    assert_eq!(colors_of(&ir, 1), [Some(blue)]);
    assert_eq!(colors_of(&ir, 2), [Some(red)]);
    assert!((3..ir.geometry.faces.len()).all(|face| colors_of(&ir, face).is_empty()));
    assert_eq!(ir.model.appearances.len(), rows + 2);

    let bindings = ir.model.appearance_bindings.len();
    super::bind(&mut ir);
    assert_eq!(ir.model.appearance_bindings.len(), bindings);
}

#[test]
fn a_binding_that_the_file_states_stays_the_only_one() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let stated = Color::from_rgba8(24, 48, 96, 255);
    let appearance = mint::<AppearanceId>("sldprt:appearance:entity53#1");
    ir.model.appearances.push(Appearance::of_color(
        appearance.clone(),
        "entity-53",
        stated,
    ));
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        mint::<AppearanceBindingId>("sldprt:appearance:binding#face:1:1"),
        AppearanceTarget::Face(ir.geometry.faces[0].id.clone()),
        appearance,
    ));
    ir.geometry.faces[0].color = Some(Color::from_rgba8(200, 16, 32, 255));

    super::bind(&mut ir);
    assert_eq!(colors_of(&ir, 0), [Some(stated)]);
}
