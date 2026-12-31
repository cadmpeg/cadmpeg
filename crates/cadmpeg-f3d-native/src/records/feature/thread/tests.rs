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

#[test]
fn an_extended_thread_names_no_face_group_without_its_two_owners() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::feature::thread::DesignThreadForm;
    use crate::records::identity::{Located, ReferenceRun};

    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Thread,
        40,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset += 200;
            draft.reference_members = ReferenceRun::located(
                (0..4)
                    .map(|ordinal| Located {
                        value: 11 + ordinal,
                        offset: 214 + 11 * u64::from(ordinal),
                    })
                    .collect(),
            );
            draft.kind_offset += 233;
            draft.feature_ordinal_offset += 233;
            draft.frame_length += 233;
            draft.paired_byte_offset += 233;
        })
        .unwrap();
    assert_eq!(
        DesignThreadForm::StandardExtended.scoped_face_groups(&scope, &[]),
        Vec::<u32>::new()
    );
}

#[test]
fn the_owner_position_of_a_typed_owners_thread_survives_the_wire() {
    use crate::records::feature::thread::DesignThreadForm;

    for (name, form) in [
        (
            "standard_owners_leading",
            DesignThreadForm::StandardOwnersLeading,
        ),
        (
            "standard_owners_trailing",
            DesignThreadForm::StandardOwnersTrailing,
        ),
    ] {
        let mut wire = thread_wire();
        wire["form"] = cadmpeg_core::json!(name);
        let construction: DesignThreadConstruction = json::from_value(wire.clone()).unwrap();
        assert_eq!(construction.form, form);
        assert_eq!(json::to_value(construction).unwrap(), wire);
    }
}

#[test]
fn the_groups_of_a_counted_thread_lead_the_first_reference_pairs() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::feature::thread::DesignThreadForm;
    use crate::records::identity::ReferenceRun;

    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Thread,
        40,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset += 200;
            draft.reference_members = ReferenceRun::unlocated(vec![11, 12, 13, 14]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    for form in [
        DesignThreadForm::StandardLegacy,
        DesignThreadForm::StandardCompact,
    ] {
        for groups in [&[11][..], &[11, 13]] {
            assert!(form.face_groups_hold(groups, &scope, &[]));
        }
        for groups in [&[][..], &[13], &[11, 12], &[11, 13, 15]] {
            assert!(!form.face_groups_hold(groups, &scope, &[]));
        }
    }
    assert!(DesignThreadForm::Standard.face_groups_hold(&[11], &scope, &[]));
    assert!(!DesignThreadForm::Standard.face_groups_hold(&[11, 13], &scope, &[]));
}
