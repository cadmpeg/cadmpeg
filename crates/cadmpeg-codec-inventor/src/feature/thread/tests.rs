// SPDX-License-Identifier: Apache-2.0
//! Sizing grammar and native operand controls.

use super::*;
use crate::test_support::thread::definition_bytes;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;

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
fn thread_definition_sizing_accepts_either_decimal_separator() -> TestResult {
    for (nominal, designation, pitch) in
        [("4.5", "M4.5x0.75", "0.75"), ("4,5", "M4,5x0,75", "0,75")]
    {
        let value = parsed(nominal, designation, "ANSI Metric M Profile", 0x10ea, pitch)?
            .sizing()
            .ok_or("missing metric sizing")?;
        assert_eq!(value.diameter.get(), 4.5);
        assert_eq!(value.pitch.get(), 0.75);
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
    for position in [0, 2, 3, 4, 5] {
        let mut value = parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?;
        value.controls[position] = 1;
        assert!(value.sizing().is_none());
    }
    assert!(decimal(&"9".repeat(400)).is_none());
    for text in ["", "-1", "+1", "1e2", "inf", "1.2.3", "."] {
        assert!(decimal(text).is_none());
    }
    Ok(())
}

#[test]
fn thread_definition_requires_exact_record_termination() -> TestResult {
    let mut bytes = definition_bytes(1, 2, "6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1");
    let arena = DecodeArena::new();
    for len in 0..bytes.len() {
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes[..len], &arena, &DecodePolicy::service())?;
        assert!(parse(&ctx, view, 19).is_err());
    }
    bytes.push(0);
    let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
    assert!(parse(&ctx, view, 19).is_err());
    Ok(())
}

#[test]
fn thread_definition_partial_loss_pins_native_operands() -> TestResult {
    assert!(partial_loss(0).is_none());
    let loss = partial_loss(3).ok_or("missing partial-definition loss")?;
    assert_eq!(loss.code.local_code(), "feature.thread-definition-partial");
    assert!(loss
        .message
        .contains("handedness, and termination operands remain native"));
    Ok(())
}

#[test]
fn thread_definition_requires_unique_typed_feature_owner_and_supported_versions() -> TestResult {
    use crate::feature::tests::{test_feature, test_label};
    use crate::record_identity::RecordTypeId;
    let mut source = test_feature(0, 9, &[]);
    source.edit(|value| value.save_version_major = 19);
    let mut label = test_label(0, 1, crate::feature::THREAD_CLASS_ID, &[]);
    label.edit(|value| {
        value.save_version_major = 19;
        value.header.owner = crate::pmdc::PmDcReference::from_packed(0x8000_0001);
    });
    let definition = Located::new(
        parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    assert!(fields(&source, &label, std::slice::from_ref(&definition))
        .diameter
        .is_some());
    let mut unrelated_parent = definition.clone();
    unrelated_parent
        .edit(|value| value.header.parent = crate::pmdc::PmDcReference::from_packed(0x8000_0010));
    assert!(fields(&source, &label, &[unrelated_parent])
        .diameter
        .is_some());
    assert!(fields(&source, &label, &[]).diameter.is_none());
    assert!(
        fields(&source, &label, &[definition.clone(), definition.clone()])
            .diameter
            .is_none()
    );
    for change in [
        "owner",
        "owner_qualifier",
        "parent_qualifier",
        "type",
        "segment",
        "version",
    ] {
        let mut invalid = definition.clone();
        match change {
            "owner" => invalid.edit(|value| {
                value.header.owner = crate::pmdc::PmDcReference::from_packed(0x8000_0002);
            }),
            "owner_qualifier" => invalid
                .edit(|value| value.header.owner = crate::pmdc::PmDcReference::from_packed(1)),
            "parent_qualifier" => invalid
                .edit(|value| value.header.parent = crate::pmdc::PmDcReference::from_packed(2)),
            "type" => invalid.identity.type_id = RecordTypeId::from_bytes([0; 16]),
            "segment" => invalid.identity.segment_token = cadmpeg_ir::identity_key!("other"),
            "version" => invalid.edit(|value| value.save_version_major = 23),
            _ => panic!("unexpected branch"),
        }
        assert!(
            fields(&source, &label, &[invalid]).diameter.is_none(),
            "{change}"
        );
    }
    source.edit(|value| value.save_version_major = 23);
    assert!(fields(&source, &label, std::slice::from_ref(&definition))
        .diameter
        .is_none());
    source.edit(|value| value.save_version_major = 19);
    label.edit(|value| value.save_version_major = 23);
    assert!(fields(&source, &label, std::slice::from_ref(&definition))
        .diameter
        .is_none());
    label.edit(|value| {
        value.save_version_major = 19;
        value.header.owner = crate::pmdc::PmDcReference::from_packed(0x8000_0001);
    });
    let mut unqualified = label.clone();
    unqualified.edit(|value| value.header.owner = crate::pmdc::PmDcReference::from_packed(1));
    assert!(
        fields(&source, &unqualified, std::slice::from_ref(&definition))
            .diameter
            .is_none()
    );
    let mut wrong = json::to_value(&label)?;
    wrong["class_id"] = cadmpeg_core::json!("00000000000000000000000000000000");
    let wrong = json::from_value(wrong)?;
    assert!(fields(&source, &wrong, &[definition]).diameter.is_none());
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
fn thread_definition_keeps_catalog_text_when_sizing_stays_native() -> TestResult {
    use crate::feature::tests::{test_feature, test_label};
    use crate::record_identity::RecordTypeId;
    let mut source = test_feature(0, 9, &[]);
    source.edit(|value| value.save_version_major = 19);
    let mut label = test_label(0, 1, crate::feature::THREAD_CLASS_ID, &[]);
    label.edit(|value| {
        value.save_version_major = 19;
        value.header.owner = crate::pmdc::PmDcReference::from_packed(0x8000_0001);
    });
    let definition = Located::new(
        parsed(
            "1",
            "synthetic designation",
            "BSP Pipe Threads",
            0x18ee,
            "20",
        )?,
        RecordTypeId::from_bytes(TYPE),
        source.identity.segment_token.clone(),
        2,
    );
    let value = fields(&source, &label, &[definition]);
    assert!(value.diameter.is_none());
    assert!(value.pitch.is_none());
    assert_eq!(
        value.standard.ok_or("missing standard")?.as_str(),
        "BSP Pipe Threads"
    );
    assert_eq!(
        value.designation.ok_or("missing designation")?.as_str(),
        "synthetic designation"
    );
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
    // Either decimal separator reads the same value.
    definition.edit(|value| value.values[5] = "3,242".to_string());
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert_eq!(fields.minor_diameter.map(PositiveLength::get), Some(3.242));
    assert!(!fields.is_partial());
    // A minor diameter that differs from the bore stays native.
    definition.edit(|value| value.values[5] = "3.3".to_string());
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert!(fields.minor_diameter.is_none());
    assert!(fields.pitch.is_some());
    assert!(fields.is_partial());
    // A pitch that differs from the designation stays native.
    definition.edit(|value| {
        value.values[5] = "3.242".to_string();
        value.values[7] = "0.8".to_string();
    });
    let fields = hole_fields(&source, &label, std::slice::from_ref(&definition), bore)
        .ok_or("missing hole thread fields")?;
    assert!(fields.minor_diameter.is_some());
    assert!(fields.pitch.is_none());
    assert!(fields.is_partial());
    // A thread-annotation label does not own the note for a hole.
    let mut thread_label = test_label(0, 1, crate::feature::THREAD_CLASS_ID, &[]);
    thread_label.edit(|value| value.save_version_major = 25);
    assert!(hole_fields(
        &source,
        &thread_label,
        std::slice::from_ref(&definition),
        bore
    )
    .is_none());
    // No note owned by the hole states no thread.
    assert!(hole_fields(&source, &label, &[], bore).is_none());
    Ok(())
}

#[test]
fn tapped_hole_thread_partial_loss_pins_native_readings() -> TestResult {
    assert!(hole_partial_loss(0).is_none());
    let loss = hole_partial_loss(2).ok_or("missing hole-thread loss")?;
    assert_eq!(loss.code.local_code(), "feature.hole-thread-partial");
    assert!(loss.message.contains("remains native"));
    assert!(layout_native_loss(0).is_none());
    let loss = layout_native_loss(3).ok_or("missing layout-native loss")?;
    assert_eq!(
        loss.code.local_code(),
        "feature.thread-definition-layout-native"
    );
    assert!(loss.message.contains("stay native"));
    Ok(())
}

#[test]
fn thread_definition_admission_spans_versions_while_sizing_stays_measured() -> TestResult {
    use crate::feature::tests::{test_feature_at, test_label};
    use crate::record_identity::RecordTypeId;
    for version in [15u8, 23, 25, 28, 30] {
        let source = test_feature_at(version, 0, 9, &[]);
        let mut label = test_label(0, 1, crate::feature::THREAD_CLASS_ID, &[]);
        label.edit(|value| value.save_version_major = version);
        let mut definition = Located::new(
            parsed("6", "M6x1", "ANSI Metric M Profile", 0x10ea, "1")?,
            RecordTypeId::from_bytes(TYPE),
            source.identity.segment_token.clone(),
            2,
        );
        definition.edit(|value| value.save_version_major = version);
        let value = fields(&source, &label, std::slice::from_ref(&definition));
        assert_eq!(
            value.standard.as_ref().map(NonBlankString::as_str),
            Some("ANSI Metric M Profile"),
            "version {version}"
        );
        assert!(
            value.diameter.is_none(),
            "sizing stays measured at 19 and 21 only, version {version}"
        );
    }
    Ok(())
}
