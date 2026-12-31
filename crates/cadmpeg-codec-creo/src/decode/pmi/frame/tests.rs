// SPDX-License-Identifier: Apache-2.0

use super::*;

const LENGTH_TOLERANCE_MM: f64 = 1.0e-12;

fn read(text: &str) -> Frame {
    Frame::read(Some(text.as_bytes()), 25.4, true)
}

#[test]
fn segment_text_reads_zones_and_independent_modifiers() {
    for (text, zone) in [
        ("⌀0.02Ⓜ", ToleranceZoneForm::CylindricalOrCircular),
        ("S⌀0.02Ⓜ", ToleranceZoneForm::Spherical),
    ] {
        let frame = read(text);
        assert!(!frame.unread);
        assert_eq!(frame.zone, Some(zone));
        assert_eq!(
            frame.modifiers,
            [ToleranceModifier::MaximumMaterialRequirement]
        );
    }
    for (text, modifier) in [
        ("0.02Ⓛ", ToleranceModifier::LeastMaterialRequirement),
        ("0.02Ⓕ", ToleranceModifier::FreeState),
        ("0.02Ⓣ", ToleranceModifier::TangentPlane),
        ("0.02\u{e002}", ToleranceModifier::StatisticalTolerance),
    ] {
        let frame = read(text);
        assert!(!frame.unread);
        assert_eq!(frame.modifiers, [modifier]);
    }
    for text in ["⌀unknown", "S0.02", "0.02ⓂⓁ", "0.02ⒻⒻ", "0.02?"] {
        let frame = read(text);
        assert!(frame.unread, "{text}");
        assert!(frame.native_options.contains_key("creo:tolerance_text"));
    }
}

#[test]
fn segment_text_scales_projection_displacement_maximum_and_unit_areas() {
    let frame = read("⌀0.02ⓂⓅ2Ⓤ0.01⌀0.03 MAX / 2 X 3");
    assert!(!frame.unread);
    assert!(frame.modifiers.contains(&ToleranceModifier::ProjectedZone {
        length: PositiveLength::new(50.8),
    }));
    assert!(
        (frame.displacement.expect("profile displacement").get() - 0.254).abs()
            < LENGTH_TOLERANCE_MM
    );
    assert!((frame.maximum.expect("maximum tolerance").get() - 0.762).abs() < LENGTH_TOLERANCE_MM);
    assert_eq!(frame.area, Some(DefinedAreaUnit::Rectangular));
    assert_eq!(frame.unit, PmiValue::new(50.8, PmiQuantity::Length));
    assert!(
        (frame.second_unit.expect("second unit length").value.get() - 76.2).abs()
            < LENGTH_TOLERANCE_MM
    );
    assert_eq!(read("0.02 / ⌀2").area, Some(DefinedAreaUnit::Circular));
    assert_eq!(read("0.02 / 2").area, None);
    for text in [
        "0.02Ⓟ0",
        "0.02Ⓤ-1",
        "0.02Ⓤ1Ⓤ2",
        "0.02⌀0.03 MAX",
        "0.02Ⓜ⌀0.01 MAX",
        "0.02 / 0",
        "0.02 / ⌀2 X 3",
        "0.02 / 2 / 3",
    ] {
        assert!(read(text).unread, "{text}");
    }
}

#[test]
fn mismatched_display_units_leave_symbolic_modifiers_and_charge_lengths() {
    let frame = Frame::read(Some("⌀0.02ⓂⓅ2Ⓤ0.01⌀0.03 MAX / 2".as_bytes()), 25.4, false);
    assert!(frame.unread);
    assert_eq!(frame.displacement, None);
    assert_eq!(frame.maximum, None);
    assert_eq!(frame.unit, None);
    assert!(frame
        .modifiers
        .contains(&ToleranceModifier::ProjectedZone { length: None }));
    assert!(!Frame::read(Some(b"0.02"), 25.4, true).unread);
    let symbolic = Frame::read(Some("⌀0.02Ⓜ".as_bytes()), 25.4, false);
    assert!(!symbolic.unread);
    assert_eq!(
        symbolic.zone,
        Some(ToleranceZoneForm::CylindricalOrCircular)
    );
    assert_eq!(
        symbolic.modifiers,
        [ToleranceModifier::MaximumMaterialRequirement]
    );
}

#[test]
fn typed_attributes_survive_missing_text_and_reject_other_types() {
    let cases: &[(&[u8], Value<'_>, Option<ToleranceModifier>)] = &[
        (
            b"PTC_GTOL_FREE_STATE",
            Value::Logical(Some(true)),
            Some(ToleranceModifier::FreeState),
        ),
        (
            b"PTC_GTOL_STATICAL_TOL",
            Value::Logical(Some(true)),
            Some(ToleranceModifier::StatisticalTolerance),
        ),
        (
            b"PTC_GTOL_TANGENT_PLANE",
            Value::Logical(Some(true)),
            Some(ToleranceModifier::TangentPlane),
        ),
        (
            b"PTC_GTOL_MATERIAL_CONDITION",
            Value::Text(b"MMC"),
            Some(ToleranceModifier::MaximumMaterialRequirement),
        ),
        (
            b"PTC_GTOL_MATERIAL_CONDITION",
            Value::Text(b"LMC"),
            Some(ToleranceModifier::LeastMaterialRequirement),
        ),
        (
            b"PTC_GTOL_DIAMETER_SYMBOL",
            Value::Logical(Some(true)),
            None,
        ),
        (b"PTC_GTOL_SET_BOUNDARY", Value::Logical(Some(true)), None),
        (b"PTC_GTOL_ALLOVER_SYMBOL", Value::Logical(Some(true)), None),
    ];
    for (name, value, modifier) in cases {
        let mut flags = Flags::default();
        assert!(!flags.add(name, *value));
        let mut frame = Frame::read(None, 1.0, true);
        frame.attributes(&flags, None, 1.0);
        assert!(!frame.unread, "{name:?}");
        if let Some(modifier) = modifier {
            assert!(frame.modifiers.contains(modifier));
        }
        if *name == b"PTC_GTOL_DIAMETER_SYMBOL" {
            assert_eq!(frame.zone, Some(ToleranceZoneForm::CylindricalOrCircular));
        }
        if matches!(*name, b"PTC_GTOL_SET_BOUNDARY" | b"PTC_GTOL_ALLOVER_SYMBOL") {
            let [ToleranceModifier::Native(native)] = frame.modifiers.as_slice() else {
                panic!("native modifier")
            };
            let cadmpeg_ir::design::names::NativeNameValue::Text(value) = &native.value else {
                panic!("native modifier name")
            };
            assert_eq!(
                value.as_str(),
                std::str::from_utf8(name).expect("attribute name")
            );
        }
        let mut flags = Flags::default();
        flags.add(name, Value::Integer(None));
        let mut frame = read("0.02");
        frame.attributes(&flags, Some(b"0.02"), 1.0);
        assert!(frame.unread);
    }
}

#[test]
fn clear_flags_disagree_with_symbols_except_for_the_tangent_plane_display() {
    for (name, text, unread) in [
        (b"PTC_GTOL_DIAMETER_SYMBOL".as_slice(), "⌀0.02", true),
        (b"PTC_GTOL_FREE_STATE", "0.02Ⓕ", true),
        (b"PTC_GTOL_STATICAL_TOL", "0.02\u{e002}", true),
        (b"PTC_GTOL_TANGENT_PLANE", "0.02Ⓣ", false),
    ] {
        let mut flags = Flags::default();
        flags.add(name, Value::Logical(Some(false)));
        let mut frame = read(text);
        frame.attributes(&flags, Some(text.as_bytes()), 25.4);
        assert_eq!(frame.unread, unread);
        assert_eq!(
            frame.tangent_display_assumed,
            name == b"PTC_GTOL_TANGENT_PLANE"
        );
    }
}

#[test]
fn conflicting_and_unknown_attributes_keep_their_native_values() {
    for (name, value, key) in [
        (
            b"PTC_GTOL_MATERIAL_CONDITION".as_slice(),
            b"other".as_slice(),
            "creo:material_condition",
        ),
        (
            b"PTC_GTOL_PROJTOLZONE_TYPE",
            b"other",
            "creo:projection_type",
        ),
        (b"PTC_PROFBOUNDARY_TYPE", b"other", "creo:profile_boundary"),
    ] {
        let mut flags = Flags::default();
        flags.add(name, Value::Text(value));
        let mut frame = read("0.02");
        frame.attributes(&flags, Some(b"0.02"), 1.0);
        assert!(frame.unread);
        assert!(frame.native_options.contains_key(key));
    }
    for value in [b"None".as_slice(), b"LMC"] {
        let mut flags = Flags::default();
        flags.add(b"PTC_GTOL_MATERIAL_CONDITION", Value::Text(value));
        let mut frame = read("0.02Ⓜ");
        frame.attributes(&flags, Some("0.02Ⓜ".as_bytes()), 25.4);
        assert!(frame.unread);
        assert_eq!(
            frame.modifiers,
            [ToleranceModifier::MaximumMaterialRequirement]
        );
    }
    for matches in [true, false] {
        let mut flags = Flags::default();
        flags.add(
            b"PTC_GTOL_PROJTOLZONE_TOL",
            Value::Real(Some(if matches { 2.0 } else { 3.0 })),
        );
        let mut frame = read("0.02Ⓟ2");
        frame.attributes(&flags, Some("0.02Ⓟ2".as_bytes()), 25.4);
        assert_eq!(frame.unread, !matches);
    }
}

#[test]
fn unit_area_fields_commit_only_after_all_required_lengths_are_read() {
    for text in ["0.02 / ⌀bad", "0.02 / 2 X bad", "0.02 / ⌀2 X 3"] {
        let frame = read(text);
        assert!(frame.unread, "{text}");
        assert_eq!(frame.unit, None);
        assert_eq!(frame.area, None);
        assert_eq!(frame.second_unit, None);
        assert!(frame.native_options.contains_key("creo:tolerance_text"));
    }
    let frame = read("0.02 / 2 X 3");
    assert!(!frame.unread);
    assert_eq!(frame.area, Some(DefinedAreaUnit::Rectangular));
    assert!(frame.unit.is_some());
    assert!(frame.second_unit.is_some());
}

#[test]
fn absent_modifier_fields_have_no_unread_value() {
    for text in [None, Some(b"".as_slice())] {
        let mut frame = Frame::read(text, 1.0, false);
        frame.attributes(&Flags::default(), text, 1.0);
        assert!(!frame.unread);
        assert!(frame.modifiers.is_empty());
    }
    let frame = Frame::read(Some(b"?"), 1.0, false);
    assert!(frame.unread);
    assert!(frame.native_options.contains_key("creo:tolerance_text"));
}

#[test]
fn readable_suffixes_do_not_hide_unknown_typed_attributes() {
    for (name, text, key) in [
        (
            b"PTC_GTOL_PROJTOLZONE_TYPE".as_slice(),
            "0.02Ⓟ2",
            "creo:projection_type",
        ),
        (
            b"PTC_PROFBOUNDARY_TYPE".as_slice(),
            "0.02Ⓤ0.01",
            "creo:profile_boundary",
        ),
    ] {
        for (value, unread) in [(b"other".as_slice(), true), (b"None".as_slice(), false)] {
            let value = if name == b"PTC_PROFBOUNDARY_TYPE" && !unread {
                b"Bilateral"
            } else {
                value
            };
            let mut flags = Flags::default();
            flags.add(name, Value::Text(value));
            let mut frame = read(text);
            frame.attributes(&flags, Some(text.as_bytes()), 25.4);
            assert_eq!(frame.unread, unread);
            assert_eq!(frame.native_options.contains_key(key), unread);
        }
    }
}

#[test]
fn share_datums_and_unit_area_display_accept_only_known_neutral_defaults() {
    for (shared, unread) in [(false, false), (true, true)] {
        let mut flags = Flags::default();
        assert!(!flags.add(
            b"PTC_GTOL_COMP_SHARE_DTM_REFS",
            Value::Logical(Some(shared))
        ));
        let mut frame = read("0.02");
        frame.attributes(&flags, Some(b"0.02"), 1.0);
        assert_eq!(frame.unread, unread);
    }
    let mut flags = Flags::default();
    flags.add(b"PTC_GTOL_COMP_SHARE_DTM_REFS", Value::Integer(Some(0)));
    let mut frame = read("0.02");
    frame.attributes(&flags, Some(b"0.02"), 1.0);
    assert!(frame.unread);

    for (value, unread) in [(b"DXD".as_slice(), false), (b"OTHER".as_slice(), true)] {
        let mut flags = Flags::default();
        assert!(!flags.add(b"PTC_GTOL_UNITAREA_DISP_TYPE", Value::Text(value)));
        let mut frame = read("0.02");
        frame.attributes(&flags, Some(b"0.02"), 1.0);
        assert_eq!(frame.unread, unread);
        assert_eq!(
            frame.native_options.contains_key("creo:unit_area_display"),
            unread
        );
    }
    let mut flags = Flags::default();
    flags.add(b"PTC_GTOL_UNITAREA_DISP_TYPE", Value::Integer(Some(1)));
    let mut frame = read("0.02");
    frame.attributes(&flags, Some(b"0.02"), 1.0);
    assert!(frame.unread);
}

#[test]
fn dual_unit_bracket_matches_converted_primary_magnitude() {
    let inch = Frame::read(Some("⌀0.030 [0.76]".as_bytes()), 25.4, true);
    assert!(!inch.unread);
    assert_eq!(inch.zone, Some(ToleranceZoneForm::CylindricalOrCircular));

    let mm = Frame::read(Some("⌀0.76 [0.030]".as_bytes()), 1.0, true);
    assert!(!mm.unread);
    assert_eq!(mm.zone, Some(ToleranceZoneForm::CylindricalOrCircular));

    let modified = Frame::read(Some("⌀0.030 [0.76]Ⓜ".as_bytes()), 25.4, true);
    assert!(!modified.unread);
    assert_eq!(
        modified.modifiers,
        [ToleranceModifier::MaximumMaterialRequirement]
    );

    for bad in [
        "⌀0.030 [0.99]",
        "⌀0.030 [0.76] [0.76]",
        "⌀0.030 [abc]",
        "⌀0.030 [0.76",
    ] {
        let frame = Frame::read(Some(bad.as_bytes()), 25.4, true);
        assert!(frame.unread, "{bad}");
        assert!(frame.native_options.contains_key("creo:tolerance_text"));
    }
    let cm = Frame::read(Some("⌀0.030 [0.76]".as_bytes()), 10.0, true);
    assert!(cm.unread);
}
