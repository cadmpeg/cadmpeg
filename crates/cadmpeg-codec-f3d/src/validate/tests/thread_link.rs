// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::thread::DesignThreadForm;

#[test]
fn standard_compact_admits_the_two_designation_offsets_after_a_two_unit_class() {
    assert!(DesignThreadForm::StandardCompact.has_standard_reference_table());
    for offset in [38, 42] {
        assert!(DesignThreadForm::StandardCompact.designation_offset_holds(
            1000 + offset,
            1000,
            "6g"
        ));
    }
    for offset in [0, 37, 39, 41, 43] {
        assert!(!DesignThreadForm::StandardCompact.designation_offset_holds(
            1000 + offset,
            1000,
            "6g"
        ));
    }
    assert!(!DesignThreadForm::StandardCompact.designation_offset_holds(10, 1000, "6g"));
}

#[test]
fn extended_standard_thread_has_one_face_group_and_a_designation_at_46() {
    assert!(!DesignThreadForm::StandardExtended.has_standard_reference_table());
    assert_eq!(
        DesignThreadForm::StandardExtended.face_groups(&[101, 102, 120, 123]),
        [101]
    );
    assert_eq!(
        DesignThreadForm::StandardExtended.face_groups(&[101, 102, 105, 106, 109, 110, 120, 123]),
        [101, 105, 109]
    );
    assert!(DesignThreadForm::StandardExtended.designation_offset_holds(1046, 1000, "6g"));
}

#[test]
fn extended_standard_thread_layout_rejects_short_prefixes_and_extra_references() {
    for delta in [34, 38, 42, 43] {
        assert!(
            !DesignThreadForm::StandardExtended.designation_offset_holds(1000 + delta, 1000, "6g")
        );
    }
    for delta in [44, 46, 50] {
        assert!(DesignThreadForm::StandardExtended.designation_offset_holds(
            1000 + delta,
            1000,
            "6g"
        ));
    }
    for count in [0, 2, 3, 5] {
        assert!(!DesignThreadForm::StandardExtended.reference_count_holds(count));
    }
    for count in [4, 6, 8] {
        assert!(DesignThreadForm::StandardExtended.reference_count_holds(count));
    }
    assert!(
        DesignThreadForm::CompactExtended(crate::records::identity::Located {
            value: std::num::NonZeroU32::new(7).unwrap(),
            offset: 1100,
        })
        .designation_offset_holds(1046, 1000, "6g")
    );
}

#[test]
fn extended_compact_thread_places_face_pairs_after_two_owners() {
    let form = DesignThreadForm::CompactExtended(crate::records::identity::Located {
        value: std::num::NonZeroU32::new(7).unwrap(),
        offset: 1100,
    });
    assert_eq!(form.face_reference_start(), 2);
    assert!(!form.has_standard_reference_table());
    assert!(form.reference_count_holds(4));
    assert!(form.reference_count_holds(6));
    assert!(!form.reference_count_holds(2));
    assert!(!form.reference_count_holds(5));
}

#[test]
fn a_longer_thread_class_moves_the_designation_by_two_bytes_per_unit() {
    let form = DesignThreadForm::StandardLegacy;
    assert!(form.designation_offset_holds(1042, 1000, "4g6g"));
    assert!(form.designation_offset_holds(1046, 1000, "4g6g"));
    assert!(!form.designation_offset_holds(1038, 1000, "4g6g"));
    assert!(form.designation_offset_holds(1036, 1000, "H"));
}
