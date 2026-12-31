// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::loss::CreoLossCode;
use crate::test_support::appearance::{colors, display, elements, RGB};
use crate::test_support::build_prt;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::topology::Color;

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
