// SPDX-License-Identifier: Apache-2.0
//! Synthetic rectangular-pattern feature records.

use crate::feature::tests::{reference, reference_list, segment, test_header};
use crate::feature::{
    PmDcPatternFamily, PmDcPatternFeature, PmDcPatternFeaturePayload,
    RECTANGULAR_PATTERN_FEATURE_TYPE,
};
use crate::record_identity::{Located, RecordTypeId};

/// A rectangular-pattern record of segment major `version` at ordinal 20 of
/// the `generated` segment, with the packed references `slots` and null
/// references in its other property slots.
pub(crate) fn pattern(version: u8, slots: &[(usize, u32)]) -> PmDcPatternFeature {
    let mut property_slots = vec![reference(0); if version >= 21 { 32 } else { 26 }];
    for &(slot, packed) in slots {
        property_slots[slot] = reference(packed);
    }
    Located::new(
        PmDcPatternFeaturePayload {
            save_version_major: version,
            header: test_header(),
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[]),
            family: PmDcPatternFamily::Rectangular,
            property_slots,
            control: 0,
            extension_values: Vec::new(),
        },
        RecordTypeId::from_bytes(RECTANGULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    )
}
