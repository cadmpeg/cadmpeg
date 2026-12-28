// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::appearance::bare_binding;

use super::uncover;

fn appearance(name: &str, base_color: Option<Color>) -> Appearance {
    let id = AppearanceId::mint(format!("test:model:appearance#{name}")).unwrap();
    Appearance {
        base_color,
        ..Appearance::new(id)
    }
}

/// The body states a colour, or takes that of its appearance. One of its faces
/// has the identifiers, and another one has a decoded appearance.
#[test]
fn a_face_loses_the_identifiers_that_hide_the_colour_of_its_body() {
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    let looks = [appearance("identifiers", None), appearance("red", red)];
    for (body_color, body_look, face_color, kept) in [
        (None, None, None, true),
        (red, None, None, false),
        (None, Some(&looks[1]), None, false),
        (None, Some(&looks[0]), None, true),
        (red, None, red, true),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        let body = ir.geometry.bodies[0].id.clone();
        let faces = [0, 1].map(|at| ir.geometry.faces[at].id.clone());
        ir.geometry.bodies[0].color = body_color;
        ir.geometry.faces[0].color = face_color;
        ir.model.appearances = looks.to_vec();
        let of_faces = faces
            .iter()
            .zip(&looks)
            .enumerate()
            .map(|(at, (face, look))| {
                bare_binding(
                    &format!("test:model:appearance-binding#face-{at}"),
                    AppearanceTarget::Face(face.clone()),
                    look.id.clone(),
                )
            });
        let of_body = body_look.map(|look| {
            bare_binding(
                "test:model:appearance-binding#body",
                AppearanceTarget::Body(body),
                look.id.clone(),
            )
        });
        ir.model.appearance_bindings = of_faces.chain(of_body).collect();
        uncover(&mut ir, &BTreeSet::from([looks[0].id.clone()]));
        let bindings = ir.model.appearance_bindings.iter();
        let bound = bindings.filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::Face(face) => Some(face),
            _ => None,
        });
        let expected = if kept { &faces[..] } else { &faces[1..] };
        let case = format!("{body_color:?} {body_look:?} {face_color:?}");
        assert!(bound.eq(expected), "{case}");
    }
}
