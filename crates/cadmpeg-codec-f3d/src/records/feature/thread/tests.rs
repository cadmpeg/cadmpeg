// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::thread::{
    DesignThreadConstruction, DesignThreadConstructionWire, DesignThreadDiameters,
};
use cadmpeg_core::serde_erase::json;

fn thread_wire() -> serde_json::Value {
    cadmpeg_core::json!({"form":"standard", "class":"6g", "designation_offset":38, "designation":"M1", "nominal_size_text":"1.0", "nominal_size":1.0, "profile":"ISO Metric profile", "major_diameter":1.0, "minor_diameter":0.5, "pitch":0.1, "pitch_diameter":0.75, "modeled":false, "angle":60.0, "face_group_record_indices":[10]})
}

#[test]
fn thread_construction_native_writer_refuses_retained_limit_before_record_completion() {
    #[derive(serde::Serialize)]
    struct Record<'a> {
        id: &'static str,
        construction: &'a DesignThreadConstruction,
    }

    let construction: DesignThreadConstruction = json::from_value(thread_wire()).unwrap();
    let record = Record {
        id: "f3d:design:thread#1",
        construction: &construction,
    };
    cadmpeg_test_support::native_serialization::assert_native_limit(
        &record,
        cadmpeg_core::json!({"id": record.id, "construction": thread_wire()}),
    );
}

#[test]
fn thread_diameters_require_strict_order_and_positive_finite_values() {
    assert!(DesignThreadDiameters::new(1.0, 0.5, 0.75).is_some());
    for (major, minor, pitch) in [(1.0, 1.0, 1.0), (1.0, 0.75, 0.5), (0.75, 0.5, 1.0)] {
        assert!(DesignThreadDiameters::new(major, minor, pitch).is_none());
    }
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for lane in 0..4 {
            let mut wire: DesignThreadConstructionWire = json::from_value(thread_wire()).unwrap();
            *[
                &mut wire.major_diameter,
                &mut wire.minor_diameter,
                &mut wire.pitch_diameter,
                &mut wire.pitch,
            ][lane] = invalid;
            assert!(DesignThreadConstruction::try_from(wire).is_err());
        }
    }
}

#[test]
fn thread_wire_rejects_blank_names_and_invalid_dimensions() {
    for field in ["designation", "profile"] {
        for blank in ["", " "] {
            let mut wire = thread_wire();
            wire[field] = cadmpeg_core::json!(blank);
            assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
        }
        let mut wire = thread_wire();
        wire[field] = cadmpeg_core::json!(" a ");
        let admitted: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(admitted).unwrap(), wire);
    }
    for (field, invalid) in [
        ("major_diameter", 0.75),
        ("minor_diameter", 0.75),
        ("pitch_diameter", 1.0),
        ("pitch", 0.0),
    ] {
        let mut wire = thread_wire();
        wire[field] = cadmpeg_core::json!(invalid);
        assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
    }
}

#[test]
fn standard_compact_form_round_trips_and_refuses_a_trailing_reference() {
    use crate::records::feature::thread::DesignThreadForm;

    let mut wire = thread_wire();
    wire["form"] = cadmpeg_core::json!("standard_compact");
    let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
    assert_eq!(construction.form, DesignThreadForm::StandardCompact);
    assert_eq!(json::to_value(&construction).unwrap(), wire);

    wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
    wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
    assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
}

#[test]
fn reference_table_shape_follows_the_form() {
    use crate::records::feature::thread::DesignThreadForm;

    for form in [
        DesignThreadForm::Standard,
        DesignThreadForm::StandardLegacy,
        DesignThreadForm::StandardCompact,
    ] {
        assert!(form.has_standard_reference_table(), "{form:?}");
    }
    for form in [
        DesignThreadForm::Compact(None),
        DesignThreadForm::CompactLegacy,
        DesignThreadForm::StandardExtended,
    ] {
        assert!(!form.has_standard_reference_table(), "{form:?}");
    }
}

#[test]
fn extended_standard_form_round_trips_and_refuses_a_hole_reference() {
    use crate::records::feature::thread::DesignThreadForm;
    let mut wire = thread_wire();
    wire["form"] = cadmpeg_core::json!("standard_extended");
    wire["designation_offset"] = cadmpeg_core::json!(46);
    let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
    assert_eq!(construction.form, DesignThreadForm::StandardExtended);
    assert_eq!(json::to_value(construction).unwrap(), wire);
    wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
    wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
    assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
}

#[test]
fn extended_compact_form_round_trips_its_hole_reference() {
    use crate::records::feature::thread::DesignThreadForm;
    let mut wire = thread_wire();
    wire["form"] = cadmpeg_core::json!("compact_extended");
    wire["designation_offset"] = cadmpeg_core::json!(46);
    assert!(json::from_value::<DesignThreadConstruction>(wire.clone()).is_err());
    wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
    wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
    let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
    assert!(matches!(
        construction.form,
        DesignThreadForm::CompactExtended(_)
    ));
    assert_eq!(json::to_value(construction).unwrap(), wire);
}

#[test]
fn compact_owned_thread_forms_preserve_wire_identity_and_reference_shape() {
    use crate::records::feature::thread::DesignThreadForm;

    for (name, form, references) in [
        (
            "compact_owners_leading",
            DesignThreadForm::CompactOwnersLeading,
            [120, 123, 101, 102],
        ),
        (
            "compact_owners_trailing",
            DesignThreadForm::CompactOwnersTrailing,
            [101, 102, 120, 123],
        ),
    ] {
        let mut wire = thread_wire();
        wire["form"] = cadmpeg_core::json!(name);
        wire["class"] = cadmpeg_core::json!("6H");
        wire["designation_offset"] = cadmpeg_core::json!(46);
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.form, form);
        assert_eq!(construction.class.as_str(), "6H");
        assert_eq!(construction.external(), None);
        assert_eq!(json::to_value(&construction).unwrap(), wire);
        assert!(form.designation_offset_holds(46, 0, "6H"));
        assert!(!form.designation_offset_holds(42, 0, "6H"));
        assert!(form.reference_count_holds(4));
        assert!(!form.reference_count_holds(2));
        assert_eq!(form.face_groups(&references), [101]);
        wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
        wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
        assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
    }
}

#[test]
fn standard_owners_leading_form_preserves_wire_identity_and_reference_shape() {
    use crate::records::feature::thread::DesignThreadForm;

    let mut wire = thread_wire();
    wire["form"] = cadmpeg_core::json!("standard_owners_leading");
    wire["designation_offset"] = cadmpeg_core::json!(42);
    let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
    assert_eq!(construction.form, DesignThreadForm::StandardOwnersLeading);
    assert!(!construction.form.has_standard_reference_table());
    assert_eq!(construction.form.face_reference_start(), 2);
    assert!(construction.form.reference_count_holds(4));
    assert!(!construction.form.reference_count_holds(2));
    assert!(construction.form.designation_offset_holds(42, 0, "6g"));
    assert!(construction.form.designation_offset_holds(38, 0, "6g"));
    assert_eq!(
        construction
            .form
            .face_groups(&[120, 123, 101, 102, 105, 106]),
        [101, 105]
    );
    assert_eq!(json::to_value(&construction).unwrap(), wire);
    wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
    wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
    assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
}

#[test]
fn every_form_states_its_thread_class() {
    for (form, class) in [
        ("standard", "6g"),
        ("standard_legacy", "2A"),
        ("standard_compact", "4g6g"),
        ("compact", "3B"),
        ("compact_legacy", "6H"),
    ] {
        let mut wire = thread_wire();
        wire["form"] = cadmpeg_core::json!(form);
        wire["class"] = cadmpeg_core::json!(class);
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.class.as_str(), class);
        assert_eq!(construction.external(), None);
        assert_eq!(json::to_value(&construction).unwrap(), wire);
    }
    let mut blank = thread_wire();
    blank["class"] = cadmpeg_core::json!("");
    assert!(json::from_value::<DesignThreadConstruction>(blank).is_err());
    let mut absent = thread_wire();
    absent.as_object_mut().unwrap().remove("class");
    assert!(json::from_value::<DesignThreadConstruction>(absent).is_err());
}

#[test]
fn numbered_inch_size_retains_decimal_and_number() {
    use super::DesignThreadNominalSize;

    let size = DesignThreadNominalSize::try_from("0.216(#12)".to_owned()).unwrap();
    assert_eq!(size.value(), Some(0.216));
    let mut wire = thread_wire();
    wire["nominal_size_text"] = cadmpeg_core::json!("0.216(#12)");
    wire["nominal_size"] = cadmpeg_core::json!(0.216);
    let construction: DesignThreadConstruction =
        cadmpeg_core::serde_erase::json::from_value(wire.clone()).unwrap();
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(construction).unwrap(),
        wire
    );
    for text in [
        "0(#12)",
        "-0.216(#12)",
        "0.216(#)",
        "0.216(#x)",
        "0.216(#12",
        "1/8(#12)",
        "NaN(#12)",
    ] {
        assert!(DesignThreadNominalSize::try_from(text.to_owned()).is_err());
    }
}
