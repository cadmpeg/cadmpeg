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

/// The body states a colour, or takes that of its appearance.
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
        for is_identifiers in [true, false] {
            let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
            let body = ir.geometry.bodies[0].id.clone();
            let face = ir.geometry.faces[0].id.clone();
            ir.geometry.bodies[0].color = body_color;
            ir.geometry.faces[0].color = face_color;
            ir.model.appearances = looks.to_vec();
            ir.model.appearance_bindings = vec![bare_binding(
                "test:model:appearance-binding#face",
                AppearanceTarget::Face(face),
                looks[usize::from(!is_identifiers)].id.clone(),
            )];
            ir.model.appearance_bindings.extend(body_look.map(|look| {
                bare_binding(
                    "test:model:appearance-binding#body",
                    AppearanceTarget::Body(body),
                    look.id.clone(),
                )
            }));
            uncover(&mut ir, &BTreeSet::from([looks[0].id.clone()]));
            let binds_face = ir
                .model
                .appearance_bindings
                .iter()
                .any(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)));
            let case = format!("{body_color:?} {body_look:?} {face_color:?} {is_identifiers}");
            assert_eq!(binds_face, kept || !is_identifiers, "{case}");
        }
    }
}
