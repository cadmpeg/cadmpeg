// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::loss::CreoLossCode;
use crate::test_support::appearance::{colors, display, elements, RGB};
use crate::test_support::{build_prt, closed_plane_visibgeom};
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::topology::{BodyKind, Color, Sense};

#[test]
fn neutral_part_color_survives_the_full_decode_and_has_no_geometry_dependency() {
    let mut bytes = colors(&[RGB]);
    bytes.extend(elements(&[(None, [0, 0xf6])]));
    let result = decode(build_prt(
        "appearance",
        &[
            ("NeuPrtSld", bytes),
            ("DispDataColor", display(RGB, "part color")),
        ],
    ));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate appearance model");
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = result.ir();
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(1.0, 0.75, 0.5, 1.0)
    );
    assert_eq!(
        ir.model.appearances.first().unwrap().name.as_deref(),
        Some("part color")
    );
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    let definition = ir.model.product_definitions.first().unwrap().id.clone();
    assert_eq!(
        ir.model.appearance_bindings.first().unwrap().target,
        AppearanceTarget::Definition(definition).into()
    );
    assert!(result.report().losses.iter().any(|loss| loss.code
        == CreoLossCode::AppearanceNameInferred.kind()
        && loss.is_about(&ir.model.appearances[0].id)));
}

#[test]
fn a_display_color_without_an_element_reference_assigns_no_color() {
    let result = decode(build_prt(
        "appearance",
        &[
            ("NeuPrtSld", colors(&[RGB])),
            ("DispDataColor", display(RGB, "unreferenced")),
        ],
    ));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate appearance model");
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result.ir().model.appearances.is_empty());
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::AppearanceColorUnbound.kind()));
}

#[test]
fn a_repeated_neutral_section_is_not_selected_by_position() {
    let mut bytes = colors(&[RGB]);
    bytes.extend(elements(&[(None, [0, 0xf6])]));
    let result = decode(build_prt(
        "appearance",
        &[("NeuPrtSld", bytes.clone()), ("NeuPrtSld", bytes)],
    ));
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::AppearanceTableUnread.kind()));
}

#[test]
fn a_label_without_a_neutral_table_has_no_stored_match() {
    let result = decode(build_prt(
        "appearance",
        &[("DispDataColor", display(RGB, "orphan"))],
    ));
    assert!(result.ir().model.appearances.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::AppearanceNameUnresolved.kind()));
}

#[test]
fn a_decoded_solid_takes_its_outside_colors_from_the_first_slot() {
    let mut bytes = colors(&[RGB, [0.5; 3]]);
    bytes.extend(elements(&[
        (Some(1), [0, 0xf6]),
        (Some(2), [1, 0xf6]),
        (Some(3), [0xf6, 0]),
        (Some(4), [0, 1]),
    ]));
    let result = decode(build_prt(
        "appearance",
        &[
            ("VisibGeom", closed_plane_visibgeom()),
            ("NeuPrtSld", bytes),
        ],
    ));
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate appearance model");
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = result.ir();
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body: {:#?}", ir.geometry.bodies);
    };
    assert_eq!(body.kind, BodyKind::Solid);
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    for (id, sense, color) in [
        ("1", Sense::Reversed, Color::new(1.0, 0.75, 0.5, 1.0)),
        ("2", Sense::Forward, Color::new(0.5, 0.5, 0.5, 1.0)),
    ] {
        let face = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == format!("creo:visibgeom:face#{id}"))
            .unwrap();
        assert_eq!(face.sense, sense);
        let binding = ir
            .model
            .appearance_bindings
            .iter()
            .find(|binding| binding.source_entity_id.as_deref() == Some(id))
            .unwrap();
        assert_eq!(
            binding.target,
            AppearanceTarget::Face(face.id.clone()).into()
        );
        let appearance = ir
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.id == binding.appearance)
            .unwrap();
        assert_eq!(appearance.base_color, color);
    }
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::AppearanceElementUnresolved.kind()));
}
