// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::thread::{
    DesignThreadConstruction, DesignThreadConstructionWire, DesignThreadDiameters,
    DesignThreadOwners,
};
use cadmpeg_core::serde_erase::json;

fn thread_wire() -> serde_json::Value {
    cadmpeg_core::json!({"external":true, "class":"6g", "designation_offset":38, "designation":"M1", "nominal_size_text":"1.0", "nominal_size":1.0, "profile":"ISO Metric profile", "major_diameter":1.0, "minor_diameter":0.5, "pitch":0.1, "pitch_diameter":0.75, "modeled":false, "angle":60.0, "full_length":true, "end": "high", "layout_assumed": false, "hand": "right", "face_group_record_indices":[10]})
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
fn a_hole_reference_needs_its_record_and_its_offset() {
    let mut wire = thread_wire();
    wire["trailing_reference_record_index"] = cadmpeg_core::json!(7);
    assert!(json::from_value::<DesignThreadConstruction>(wire.clone()).is_err());
    wire["trailing_reference_offset"] = cadmpeg_core::json!(99);
    let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
    let hole = construction.hole.unwrap();
    assert_eq!((hole.value.get(), hole.offset), (7, 99));
    assert_eq!(json::to_value(&construction).unwrap(), wire);
    wire.as_object_mut()
        .unwrap()
        .remove("trailing_reference_record_index");
    assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
}

#[test]
fn a_thread_keeps_its_owners_and_its_full_length_flag() {
    for full_length in [false, true] {
        let mut wire = thread_wire();
        wire["full_length"] = cadmpeg_core::json!(full_length);
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.owners, None);
        assert_eq!(json::to_value(&construction).unwrap(), wire);
        wire["owners"] =
            cadmpeg_core::json!({"length_record_index": 123, "offset_record_index": 120});
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.full_length, full_length);
        assert_eq!(
            construction.owners,
            Some(DesignThreadOwners {
                length_record_index: 123,
                offset_record_index: 120,
            })
        );
        assert_eq!(json::to_value(&construction).unwrap(), wire);
    }
}

#[test]
fn the_side_the_hand_and_the_layout_flag_are_required_and_round_trip() {
    for (field, values) in [
        ("external", cadmpeg_core::json!([false, true])),
        ("end", cadmpeg_core::json!(["high", "low"])),
        ("layout_assumed", cadmpeg_core::json!([false, true])),
        ("hand", cadmpeg_core::json!(["left", "right"])),
    ] {
        for value in values.as_array().unwrap() {
            let mut wire = thread_wire();
            wire[field] = value.clone();
            let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
            assert_eq!(json::to_value(&construction).unwrap(), wire);
        }
        let mut wire = thread_wire();
        wire.as_object_mut().unwrap().remove(field);
        assert!(json::from_value::<DesignThreadConstruction>(wire).is_err());
    }
}

#[test]
fn a_thread_states_its_class() {
    for class in ["6g", "2A", "4g6g", "3B", "6H"] {
        let mut wire = thread_wire();
        wire["class"] = cadmpeg_core::json!(class);
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.class.as_str(), class);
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
