// SPDX-License-Identifier: Apache-2.0
//! Synthetic rectangular-pattern feature records.

use crate::feature::tests::{reference, reference_list, segment, test_header};
use crate::feature::{
    PmDcPatternFamily, PmDcPatternFeature, PmDcPatternFeaturePayload,
    RECTANGULAR_PATTERN_FEATURE_TYPE,
};
use crate::record_identity::{Located, RecordTypeId};

/// A rectangular-pattern record of segment major `version` at ordinal 20 of
/// the `generated` segment, with the packed references `slots`, null
/// references in its other property slots, and the fixed-spacing extension
/// values of a grid with `count` instances.
pub(crate) fn pattern(version: u8, count: u32, slots: &[(usize, u32)]) -> PmDcPatternFeature {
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
            extension_values: match version {
                0..=28 => Vec::new(),
                _ => {
                    let mut values = vec![0; if version == 29 { 8 } else { 14 }];
                    values[5] = count;
                    values
                }
            },
        },
        RecordTypeId::from_bytes(RECTANGULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    )
}
