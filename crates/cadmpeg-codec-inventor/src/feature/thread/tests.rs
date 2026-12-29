// SPDX-License-Identifier: Apache-2.0
//! Sizing grammar and native operand controls.

use super::*;
use crate::test_support::thread::{definition_bytes, definition_bytes_with_control_text};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn parsed(
    nominal: &str,
    designation: &str,
    standard: &str,
    form: u32,
    pitch: &str,
) -> TestResult<DefinitionPayload> {
    let bytes = definition_bytes(1, 2, nominal, designation, standard, form, pitch);
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
    Ok(parse(&ctx, view, 19)?)
}

#[test]
fn thread_definition_metric_coarse_and_fine_use_explicit_pitch() -> TestResult {
    for (standard, forms) in [
        (
            "ANSI Metric M Profile",
            &[0x00ca, 0x10ca, 0x10ce, 0x10ea, 0x10ee][..],
        ),
        ("ISO Metric profile", &[0x00ca, 0x10ee][..]),
    ] {
        for &form in forms {
            for (designation, text_pitch, pitch) in [("M6x1", "1", 1.0), ("M6x0.75", "0.75", 0.75)]
            {
                let definition = parsed("6", designation, standard, form, text_pitch)?;
                let value = definition.sizing().ok_or("missing metric sizing")?;
                assert_eq!(value.diameter.get(), 6.0);
                assert_eq!(value.pitch.get(), pitch);
                assert_eq!(definition.standard.as_str(), standard);
                assert_eq!(definition.designation.as_str(), designation);
            }
        }
    }
    Ok(())
}

#[test]
fn thread_definition_inch_coarse_and_fine_convert_tpi() -> TestResult {
    for (designation, tpi, pitch) in [
        ("1/4-20 UNC", "20", 1.27),
        ("1/4-28 UNF", "28", 25.4 / 28.0),
    ] {
        let value = parsed(
            "0.25",
            designation,
            "ANSI Unified Screw Threads",
            0x18f2,
            tpi,
        )?
        .sizing()
        .ok_or("missing inch sizing")?;
        assert_eq!(value.diameter.get(), 6.35);
        assert_eq!(value.pitch.get(), pitch);
    }
    Ok(())
}

#[test]
fn thread_definition_rejects_reversed_units_mismatches_and_unresolved_forms() -> TestResult {
    for (nominal, designation, standard, form, pitch) in [
        ("6", "M6x1", "ANSI Metric M Profile", 0x18f2, "1"),
        (
            "0.25",
            "1/4-20 UNC",
            "ANSI Unified Screw Threads",
            0x10ea,
            "20",
        ),
        ("6", "M6x1", "BSP Pipe Threads", 0x10ea, "1"),
        ("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "0.75"),
        ("5", "M6x1", "ANSI Metric M Profile", 0x10ea, "1"),
        ("6", "M6", "ANSI Metric M Profile", 0x10ea, "1"),
        ("6", "M6x-1", "ANSI Metric M Profile", 0x10ea, "-1"),
        ("6", "M6x0", "ANSI Metric M Profile", 0x10ea, "0"),
        (
            "0.25",
            "1/4-20 UNC",
            "ANSI Unified Screw Threads",
            0x18f2,
            "28",
        ),
        (
            "0.25",
            "1/0-20 UNC",
            "ANSI Unified Screw Threads",
            0x18f2,
            "20",
        ),
        (
            "0.25",
            "1/4-20 OTHER",
            "ANSI Unified Screw Threads",
            0x18f2,
            "20",
        ),
        ("NaN", "M6x1", "ANSI Metric M Profile", 0x10ea, "1"),
        ("6", "M6x1", "ANSI Metric M Profile", 0x10eb, "1"),
    ] {
        assert!(parsed(nominal, designation, standard, form, pitch)?
            .sizing()
            .is_none());
    }
    for position in [0, 2, 3] {
        let mut value = parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?;
        value.controls_prefix[position] = 1;
        assert!(value.sizing().is_none());
    }
    {
        let mut value = parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?;
        value.control_text = "0.30".to_owned();
        assert!(value.sizing().is_none());
    }
    {
        let mut value = parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?;
        value.controls_suffix = 1;
        assert!(value.sizing().is_none());
    }
    assert!(decimal(&"9".repeat(400)).is_none());
    for text in ["", "-1", "+1", "1e2", "inf", "1.2.3", "."] {
        assert!(decimal(text).is_none());
    }
    Ok(())
}

#[test]
fn thread_definition_version_21_requires_its_measured_metric_forms() -> TestResult {
    for (standard, form, designation, pitch, admitted) in [
        ("ANSI Metric M Profile", 0x10ea, "M6x1", "1", true),
        ("ANSI Metric M Profile", 0x10ee, "M6x0.75", "0.75", true),
        ("ANSI Metric M Profile", 0x10ca, "M6x1", "1", false),
        ("ISO Metric profile", 0x10ee, "M6x1", "1", false),
        (
            "ANSI Unified Screw Threads",
            0x18f2,
            "1/4-20 UNC",
            "20",
            false,
        ),
    ] {
        let bytes = definition_bytes(1, 2, "6", designation, standard, form, pitch);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
        let value = parse(&ctx, view, 21)?;
        assert_eq!(value.sizing().is_some(), admitted);
    }
    for version in [18, 23, 28] {
        let mut value = parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?;
        value.save_version_major = version;
        assert!(value.sizing().is_none());
    }
    Ok(())
}

#[test]
fn tapped_hole_thread_note_states_validated_minor_diameter_and_pitch() -> TestResult {
    use crate::feature::tests::{test_feature_at, test_label};
    use crate::record_identity::RecordTypeId;
    let source = test_feature_at(25, 0, 9, &[]);
    let mut label = test_label(0, 1, crate::feature::HOLE_CLASS_ID, &[]);
    label.edit(|value| value.save_version_major = 25);
    let mut definition = Located::new(
        parsed("4", "M4x0.7", "ISO Metric profile", 0xee, "0.7")?,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    definition.edit(|value| {
        value.save_version_major = 25;
        value.values[5] = "3.242".to_string();
    });
    let bore = PositiveLength::new(3.242).ok_or("bore diameter")?;
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert_eq!(
        fields.standard.as_ref().map(NonBlankString::as_str),
        Some("ISO Metric profile")
    );
    assert_eq!(
        fields.designation.as_ref().map(NonBlankString::as_str),
        Some("M4x0.7")
    );
    assert_eq!(
        fields.class.as_ref().map(NonBlankString::as_str),
        Some("synthetic class")
    );
    assert_eq!(fields.minor_diameter.map(PositiveLength::get), Some(3.242));
    assert_eq!(fields.pitch.map(PositiveLength::get), Some(0.7));
    assert!(!fields.is_partial());
    definition.edit(|value| value.values[5] = "3,242".to_string());
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert_eq!(fields.minor_diameter.map(PositiveLength::get), Some(3.242));
    assert!(!fields.is_partial());
    definition.edit(|value| value.values[5] = "3.3".to_string());
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert!(fields.minor_diameter.is_none());
    assert!(fields.pitch.is_some());
    assert!(fields.is_partial());
    definition.edit(|value| {
        value.values[5] = "3.242".to_string();
        value.values[7] = "0.8".to_string();
    });
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert!(fields.minor_diameter.is_some());
    assert!(fields.pitch.is_none());
    assert!(fields.is_partial());
    let mut thread_label = test_label(0, 1, crate::feature::THREAD_CLASS_ID, &[]);
    thread_label.edit(|value| value.save_version_major = 25);
    assert!(hole_fields(
        &source,
        &thread_label,
        std::slice::from_ref(&definition),
        bore
    )
    .is_none());
    assert!(hole_fields(&source, &label, &[], bore).is_none());
    Ok(())
}

#[test]
fn blank_class_marks_the_tapped_hole_thread_partial() -> TestResult {
    use crate::feature::tests::{test_feature_at, test_label};
    use crate::record_identity::RecordTypeId;
    let source = test_feature_at(25, 0, 9, &[]);
    let mut label = test_label(0, 1, crate::feature::HOLE_CLASS_ID, &[]);
    label.edit(|value| value.save_version_major = 25);
    let mut definition = Located::new(
        parsed("4", "M4x0.7", "ISO Metric profile", 0xee, "0.7")?,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    definition.edit(|value| {
        value.save_version_major = 25;
        value.values[5] = "3.242".to_string();
        value.class.clear();
    });
    let bore = PositiveLength::new(3.242).ok_or("bore diameter")?;
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert!(fields.class.is_none());
    assert!(fields.standard.is_some());
    assert!(fields.designation.is_some());
    assert_eq!(fields.minor_diameter.map(PositiveLength::get), Some(3.242));
    assert_eq!(fields.pitch.map(PositiveLength::get), Some(0.7));
    assert!(fields.is_partial());
    Ok(())
}

#[test]
fn hole_partial_loss_reports_a_blank_class_as_staying_native() {
    let note = hole_partial_loss(1).expect("partial tapped hole");
    assert_eq!(
        note.message,
        "Transferred 1 Inventor tapped-hole thread note(s); a blank standard, designation, or class, or a minor-diameter or pitch reading that failed its check, stays native."
    );
}

#[test]
fn thread_definition_with_control_text_parses_and_transfers_tapped_hole_fields() -> TestResult {
    use crate::feature::tests::{test_feature_at, test_label};
    use crate::record_identity::RecordTypeId;
    let bytes = definition_bytes_with_control_text(
        1,
        2,
        "3",
        "M3x0.5",
        "ANSI Metric M Profile",
        0x10ce,
        "0.30",
        "0.5",
    );
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
    let mut payload = parse(&ctx, view, 25)?;
    assert_eq!(payload.control_text, "0.30");
    assert!(payload.sizing().is_none());
    payload.values[5] = "2.459".to_owned();
    let source = test_feature_at(25, 0, 9, &[]);
    let mut label = test_label(0, 1, crate::feature::HOLE_CLASS_ID, &[]);
    label.edit(|value| value.save_version_major = 25);
    let definition = Located::new(
        payload,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    let bore = PositiveLength::new(2.459).ok_or("bore diameter")?;
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert_eq!(
        fields.standard.as_ref().map(NonBlankString::as_str),
        Some("ANSI Metric M Profile")
    );
    assert_eq!(
        fields.designation.as_ref().map(NonBlankString::as_str),
        Some("M3x0.5")
    );
    assert_eq!(fields.minor_diameter.map(PositiveLength::get), Some(2.459));
    assert_eq!(fields.pitch.map(PositiveLength::get), Some(0.5));
    assert!(!fields.is_partial());
    Ok(())
}

#[test]
fn unified_tapped_hole_converts_minor_diameter_from_inches_to_mm() -> TestResult {
    use crate::feature::tests::{test_feature_at, test_label};
    use crate::record_identity::RecordTypeId;
    let bytes = definition_bytes_with_control_text(
        1,
        2,
        "1/4",
        "1/4-20 UNC",
        "ANSI Unified Screw Threads",
        0x18f2,
        "",
        "20",
    );
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
    let mut payload = parse(&ctx, view, 25)?;
    payload.values[5] = "0.196".to_owned();
    let source = test_feature_at(25, 0, 9, &[]);
    let mut label = test_label(0, 1, crate::feature::HOLE_CLASS_ID, &[]);
    label.edit(|value| value.save_version_major = 25);
    let definition = Located::new(
        payload,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    let bore = PositiveLength::new(0.196 * MILLIMETRES_PER_INCH).ok_or("bore diameter")?;
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert_eq!(
        fields.minor_diameter.map(PositiveLength::get),
        Some(0.196 * MILLIMETRES_PER_INCH)
    );
    assert!(!fields.is_partial());
    Ok(())
}

#[test]
fn parse_decimal_accepts_comma_and_flags_three_digit_comma_fraction() {
    assert_eq!(
        parse_decimal("1,25"),
        Some(Decimal {
            value: 1.25,
            ambiguous_comma: false,
        })
    );
    assert_eq!(
        parse_decimal("1,250"),
        Some(Decimal {
            value: 1.25,
            ambiguous_comma: true,
        })
    );
    assert_eq!(
        parse_decimal("1.250"),
        Some(Decimal {
            value: 1.25,
            ambiguous_comma: false,
        })
    );
    let loss = decimal_comma_loss(1).expect("decimal comma loss");
    assert_eq!(
        loss.code.local_code(),
        "feature.thread-decimal-comma-assumed"
    );
}
