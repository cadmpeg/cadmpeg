// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::pmi::modifiers::DatumModifier;

use super::datum_part;

#[test]
fn frame_decorations_keep_first_values_and_reject_unknown_logicals() {
    use super::{add_attribute, Tolerance};
    use crate::attributes::{Attribute, Value};

    let attribute = |name, value| Attribute {
        name,
        value,
        owner: Some(42),
        negative_owner: false,
        owner_type: Some(3),
        unit: b"",
        offset: 17,
        end: 18,
    };
    let mut tolerance = Tolerance::default();
    add_attribute(
        &mut tolerance,
        attribute(b"PTC_GTOL_ALLAROUND_SYMBOL", Value::Logical(Some(false))),
    );
    add_attribute(
        &mut tolerance,
        attribute(b"PTC_GTOL_ALLAROUND_SYMBOL", Value::Logical(Some(true))),
    );
    assert_eq!(tolerance.all_around, Some(false));
    assert!(tolerance.duplicate);
    add_attribute(
        &mut tolerance,
        attribute(b"PTC_GTOL_ALLAROUND_SYMBOL", Value::Logical(None)),
    );
    assert!(tolerance.invalid_decoration);
    add_attribute(
        &mut tolerance,
        attribute(b"PTC_GTOL_TEXT_BELOW", Value::Text("A↔B".as_bytes())),
    );
    add_attribute(
        &mut tolerance,
        attribute(b"PTC_GTOL_TEXT_BELOW", Value::Text(b"other")),
    );
    assert_eq!(tolerance.text_below, Some(("A↔B".as_bytes(), 17)));
}

#[test]
fn reads_datum_material_modifiers_from_labels() {
    assert_eq!(
        datum_part("EⓂ"),
        Some(("E", Some(DatumModifier::MaximumMaterialRequirement)))
    );
    assert_eq!(
        datum_part("HⓁ"),
        Some(("H", Some(DatumModifier::LeastMaterialRequirement)))
    );
    assert_eq!(datum_part("A"), Some(("A", None)));
    assert_eq!(datum_part("A?"), None);
}

#[test]
fn a_datum_label_of_another_type_marks_only_its_own_segment() {
    use crate::attributes::{Attribute, Value};
    for (name, expected) in [
        (b"PTC_GTOL_1_DTM_PRIM_STRING".as_slice(), [true, false]),
        (b"PTC_GTOL_2_DTM_PRIM_STRING", [false, true]),
    ] {
        let mut tolerance = super::Tolerance::default();
        let attribute = Attribute {
            name,
            value: Value::Integer(None),
            owner: Some(1),
            negative_owner: false,
            owner_type: Some(219),
            unit: b"",
            offset: 1,
            end: 2,
        };
        super::add_attribute(&mut tolerance, attribute);
        assert_eq!(tolerance.invalid_datums, expected);
        let mut tolerance = super::Tolerance::default();
        super::add_attribute(
            &mut tolerance,
            Attribute {
                value: Value::Text(b"A"),
                ..attribute
            },
        );
        assert_eq!(tolerance.invalid_datums, [false, false]);
    }
}
