// SPDX-License-Identifier: Apache-2.0
//! The count that a parameter owner stores for a value with a fraction.

use super::super::parameters::validate_parameter_owners;
use super::findings_of;
use crate::design::test_support::parameter_owner_wire;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterDraft, DesignParameterOwner,
    DesignParameterOwnerWire, DesignParameterSource,
};
use cadmpeg_ir::scalar::FiniteReal;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const OWNER: u32 = 60;

/// Whether an owner of `frame_length` bytes that stores `stored` fits a
/// parameter with the value `value`.
fn fits(frame_length: u64, value: f64, stored: f64) -> bool {
    let [parameter, companion] = [OWNER + 1, OWNER + 2];
    let mut native = F3dNative::default();
    native.design_parameters.push(
        DesignParameter::try_from(DesignParameterDraft {
            id: format!("{STREAM}:design-parameter#{parameter}"),
            byte_offset: 200,
            class_tag: "305".to_owned().try_into().unwrap(),
            record_index: parameter,
            source_ordinal: 0,
            source: DesignParameterSource::new("CountV".into(), Some(OWNER), None).unwrap(),
            expression: value.to_string(),
            expression_offset: 240,
            source_kind_offset: 260,
            unit: None,
            name: "d1".into(),
            name_offset: 280,
            evaluated_value: value,
            evaluated_value_offset: 290,
        })
        .unwrap(),
    );
    native.design_parameter_owners.push(
        DesignParameterOwner::try_from(DesignParameterOwnerWire {
            frame_length,
            evaluated_value: FiniteReal::new(stored).unwrap(),
            ..parameter_owner_wire(STREAM, 40, OWNER)
        })
        .unwrap(),
    );
    native
        .design_parameter_companions
        .push(DesignParameterCompanion::unbound(
            format!("{STREAM}:design-parameter-companion#{companion}"),
            300,
            "258".to_owned().try_into().unwrap(),
            companion,
            OWNER,
            std::num::NonZeroU64::new(1).unwrap(),
            342,
        ));
    for record_index in [OWNER, parameter, companion] {
        native.design_record_headers.push(DesignRecordHeader {
            id: format!("{STREAM}:design-record-header#{record_index}"),
            record_index,
            class_tag: "305".to_owned().try_into().unwrap(),
            byte_offset: 0,
        });
    }
    findings_of(&native, validate_parameter_owners).is_empty()
}

#[test]
fn a_counted_owner_stores_the_whole_part_of_its_parameter() {
    const COUNTED: u64 = 100;
    const SCALAR: u64 = 104;
    for (frame_length, value, stored, expected) in [
        (COUNTED, 7.0, 7.0, true),
        (COUNTED, 7.25, 7.0, true),
        (COUNTED, 7.75, 7.0, true),
        (COUNTED, 7.75, 8.0, false),
        (COUNTED, 7.25, 6.0, false),
        (SCALAR, 7.25, 7.25, true),
        (SCALAR, 7.25, 7.0, false),
    ] {
        assert_eq!(
            fits(frame_length, value, stored),
            expected,
            "{frame_length} {value} {stored}"
        );
    }
}

#[test]
fn a_text_owner_as_short_as_a_counted_owner_stores_no_count() {
    let wire = |frame_length| DesignParameterOwnerWire {
        frame_length,
        ..parameter_owner_wire(STREAM, 40, OWNER)
    };
    let empty = RecordedValue {
        value: String::new(),
        offset: 44,
    };
    let text = DesignParameterOwner::from_text_parts(wire(100), empty).unwrap();
    assert!(!text.stores_count());
    assert!(DesignParameterOwner::try_from(wire(100))
        .unwrap()
        .stores_count());
}
