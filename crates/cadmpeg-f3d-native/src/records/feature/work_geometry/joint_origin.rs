// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::bytes::{local_reference_target, marked_references};
use crate::layout::{
    coordinate_system_direct_carrier_v16 as coordinate_system,
    joint_origin_direct_carrier_369 as short, joint_origin_direct_carrier_391 as long,
    joint_origin_direct_carrier_412 as extended, joint_origin_direct_carrier_v16 as counted,
    joint_origin_identity_carrier_v16 as identity, joint_origin_scope_carrier_separation,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope,
};

const JOINT_ORIGIN_TYPE: (&str, u32) = ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2);
const COORDINATE_SYSTEM_TYPE: (&str, u32) = ("4AE62DA3-1846-4C99-8B7F-41F09A397353", 0);
const PLACEMENT_TYPE_GUID: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
const INPUT_REFERENCE_LEN: usize = counted::LEN - counted::SCOPE_BACKLINK;
const SCALAR_OWNERS_LEN: usize = 4 * INPUT_REFERENCE_LEN;
const INPUT_COUNTS: std::ops::RangeInclusive<u32> = 1..=4;
const LENGTH_SELECTED_COUNTS: [u32; 2] = [2, 4];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignJointOriginCarrierEvidence {
    pub frame_length: u64,
    pub prefix: NativeBytes,
    pub scope_backlink: NativeBytes<[u8; 11]>,
}

impl DesignJointOriginCarrierEvidence {
    pub fn stores_identity_marker(&self) -> bool {
        const MARKER_OFFSET: usize = identity::IDENTITY_MARKER - short::ZERO_PREFIX;
        self.prefix
            .get(MARKER_OFFSET)
            .is_some_and(|marker| *marker == 1)
    }
}

pub struct DirectJointOriginCarrier {
    pub record_index: u32,
    pub start: u64,
    pub length: usize,
    pub matrix: usize,
    prefix_end: usize,
    pub scope_backlink: usize,
    pub construction_reference: usize,
    pub reference_suffix: &'static [u8],
    stores_flip: bool,
    pub is_identity: bool,
    prefix_marker: Option<usize>,
    inputs: Option<u32>,
    input_count: usize,
    empty_value_count: Option<usize>,
    scope_type: (&'static str, u32),
    version: u32,
}

impl DirectJointOriginCarrier {
    pub fn for_scope(scope: &DesignParameterScope, length: usize) -> Vec<Self> {
        if scope.kind() == DesignFeatureKind::CoordinateSystem {
            return Self::coordinate_system(scope, length)
                .into_iter()
                .chain(Self::coordinate_system_identity(scope, length))
                .collect();
        }
        Self::forms(scope)
            .map(|forms| {
                forms
                    .into_iter()
                    .chain(Self::counted(scope, length))
                    .chain(Self::identity(scope, length))
                    .chain(Self::without_values(scope, length))
                    .chain(Self::without_values_identity(scope, length))
                    .filter(|carrier| carrier.length == length)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn location(scope: &DesignParameterScope) -> Option<(u32, u64)> {
        if !matches!(
            scope.kind(),
            DesignFeatureKind::JointOrigin | DesignFeatureKind::CoordinateSystem
        ) {
            return None;
        }
        let record_index = scope.record_index.checked_add(1)?;
        if scope.reference_members().values().next() != Some(&record_index) {
            return None;
        }
        let start = scope
            .paired_byte_offset()
            .checked_add(u64_from_index(joint_origin_scope_carrier_separation::LEN))?;
        Some((record_index, start))
    }

    fn forms(scope: &DesignParameterScope) -> Option<[Self; 3]> {
        let (record_index, start) = Self::location(scope)?;
        let short = Self {
            record_index,
            start,
            length: short::LEN,
            matrix: short::MATRIX,
            prefix_end: short::MATRIX,
            scope_backlink: short::SCOPE_BACKLINK,
            construction_reference: short::CONSTRUCTION_REFERENCE,
            reference_suffix: &short::ZERO_AFTER_REFERENCE_VALUE,
            stores_flip: false,
            is_identity: false,
            prefix_marker: None,
            inputs: None,
            input_count: counted::INPUT_COUNT,
            empty_value_count: None,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 6,
        };
        let long = Self {
            length: long::LEN,
            matrix: long::MATRIX,
            prefix_end: long::MATRIX,
            scope_backlink: long::SCOPE_BACKLINK,
            ..short
        };
        let extended = Self {
            record_index,
            start,
            length: extended::LEN,
            matrix: extended::MATRIX,
            prefix_end: extended::MATRIX,
            scope_backlink: extended::SCOPE_BACKLINK,
            construction_reference: extended::CONSTRUCTION_REFERENCE,
            reference_suffix: &extended::REFERENCE_SUFFIX_VALUE,
            stores_flip: false,
            is_identity: false,
            prefix_marker: None,
            inputs: None,
            input_count: counted::INPUT_COUNT,
            empty_value_count: None,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 8,
        };
        Some([short, long, extended])
    }

    fn counted(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let (record_index, start) = Self::location(scope)?;
        let extra = length.checked_sub(counted::LEN)?;
        if !extra.is_multiple_of(INPUT_REFERENCE_LEN) {
            return None;
        }
        let inputs = u32::try_from(extra.checked_div(INPUT_REFERENCE_LEN)?.checked_add(1)?).ok()?;
        if !INPUT_COUNTS.contains(&inputs) {
            return None;
        }
        Some(Self {
            record_index,
            start,
            length,
            matrix: counted::MATRIX,
            prefix_end: counted::MATRIX,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            construction_reference: counted::CONSTRUCTION_REFERENCE,
            reference_suffix: &counted::REFERENCE_SUFFIX_VALUE,
            stores_flip: true,
            is_identity: false,
            prefix_marker: Some(counted::PREFIX_MARKER),
            inputs: (!LENGTH_SELECTED_COUNTS.contains(&inputs)).then_some(inputs),
            input_count: counted::INPUT_COUNT,
            empty_value_count: None,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 16,
        })
    }

    fn shifted_counted(
        scope: &DesignParameterScope,
        length: usize,
        counted_length: usize,
        input_count: usize,
    ) -> Option<Self> {
        let carrier = Self::counted(scope, counted_length)?;
        let extra = carrier.length.checked_sub(counted::LEN)?;
        Some(Self {
            length,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            inputs: u32::try_from(extra.checked_div(INPUT_REFERENCE_LEN)?.checked_add(1)?).ok(),
            input_count,
            ..carrier
        })
    }

    fn identity(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        const OMITTED: usize = counted::INPUT_COUNT - identity::INPUT_COUNT;
        const IDENTITY_PREFIX_END: usize = identity::IDENTITY_MARKER + 1;
        Some(Self {
            matrix: identity::IDENTITY_MARKER,
            prefix_end: IDENTITY_PREFIX_END,
            is_identity: true,
            ..Self::shifted_counted(
                scope,
                length,
                length.checked_add(OMITTED)?,
                identity::INPUT_COUNT,
            )?
        })
    }

    fn without_values(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        const INPUT_COUNT: usize = counted::INPUT_COUNT - SCALAR_OWNERS_LEN;
        const VALUE_COUNT: usize = INPUT_COUNT - std::mem::size_of::<u32>();
        Some(Self {
            empty_value_count: Some(VALUE_COUNT),
            ..Self::shifted_counted(
                scope,
                length,
                length.checked_add(SCALAR_OWNERS_LEN)?,
                INPUT_COUNT,
            )?
        })
    }

    fn without_values_identity(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        const OMITTED: usize = counted::INPUT_COUNT - identity::INPUT_COUNT;
        const IDENTITY_PREFIX_END: usize = identity::IDENTITY_MARKER + 1;
        let carrier = Self::without_values(scope, length.checked_add(OMITTED)?)?;
        Some(Self {
            length,
            matrix: identity::IDENTITY_MARKER,
            prefix_end: IDENTITY_PREFIX_END,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            is_identity: true,
            input_count: carrier.input_count.checked_sub(OMITTED)?,
            empty_value_count: Some(carrier.empty_value_count?.checked_sub(OMITTED)?),
            ..carrier
        })
    }

    pub fn prefix_end(&self) -> usize {
        self.prefix_end
    }

    fn coordinate_system(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        const SHIFT: usize = coordinate_system::INPUT_COUNT - counted::INPUT_COUNT;
        Some(Self {
            reference_suffix: &coordinate_system::REFERENCE_SUFFIX_VALUE,
            stores_flip: false,
            scope_type: COORDINATE_SYSTEM_TYPE,
            ..Self::shifted_counted(
                scope,
                length,
                length.checked_sub(SHIFT)?,
                coordinate_system::INPUT_COUNT,
            )?
        })
    }

    fn coordinate_system_identity(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        const OMITTED: usize = counted::INPUT_COUNT - identity::INPUT_COUNT;
        const IDENTITY_PREFIX_END: usize = identity::IDENTITY_MARKER + 1;
        let carrier = Self::coordinate_system(scope, length.checked_add(OMITTED)?)?;
        Some(Self {
            length,
            matrix: identity::IDENTITY_MARKER,
            prefix_end: IDENTITY_PREFIX_END,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            is_identity: true,
            input_count: carrier.input_count.checked_sub(OMITTED)?,
            ..carrier
        })
    }

    pub fn assumed_inputs(&self) -> Option<u32> {
        self.inputs
            .filter(|inputs| self.scope_type == COORDINATE_SYSTEM_TYPE && *inputs > 2)
    }

    fn stored_inputs(&self, frame: &[u8]) -> Option<Vec<u32>> {
        let mut view = View::over_retained(frame);
        view.seek(self.input_count)?;
        marked_references(&mut view).filter(|inputs| !inputs.contains(&0))
    }

    pub fn admits_inputs(&self, frame: &[u8]) -> bool {
        if self
            .empty_value_count
            .is_some_and(|at| View::u32_le_at(frame, at) != Some(0))
        {
            return false;
        }
        self.inputs.is_none_or(|inputs| {
            self.stored_inputs(frame)
                .is_some_and(|stored| u32::try_from(stored.len()) == Ok(inputs))
        })
    }

    pub fn input_records(scope: &DesignParameterScope, bytes: &[u8]) -> Option<Vec<u32>> {
        let evidence = scope.joint_origin_frame()?.carrier.as_ref()?;
        let length = usize::try_from(evidence.frame_length).ok()?;
        let carrier = Self::for_scope(scope, length).into_iter().find(|carrier| {
            carrier.version == 16 && carrier.is_identity == evidence.stores_identity_marker()
        })?;
        let start = usize::try_from(carrier.start).ok()?;
        carrier
            .stored_inputs(bytes.get(start..start.checked_add(length)?)?)
            .filter(|inputs| {
                u32::try_from(inputs.len()).is_ok_and(|count| INPUT_COUNTS.contains(&count))
            })
    }

    pub fn has_registered_types<'a>(
        &self,
        scope: &DesignParameterScope,
        lookup: impl Fn(u64) -> Option<(&'a str, u32)>,
    ) -> bool {
        let matches = |record_index, expected_guid: &str, expected_version| {
            lookup(u64::from(record_index)).is_some_and(|(guid, version)| {
                guid.eq_ignore_ascii_case(expected_guid) && version == expected_version
            })
        };
        matches(scope.record_index, self.scope_type.0, self.scope_type.1)
            && matches(self.record_index, PLACEMENT_TYPE_GUID, self.version)
    }

    fn admits_suffix(&self, suffix: &[u8]) -> bool {
        if self.stores_flip {
            matches!(
                suffix.strip_prefix(self.reference_suffix),
                Some([0 | 1, marker]) if *marker == u8::from(self.is_identity)
            )
        } else if self.is_identity {
            matches!(
                (suffix.split_last(), self.reference_suffix.split_last()),
                (Some((1, stored)), Some((_, expected))) if stored == expected
            )
        } else {
            suffix == self.reference_suffix
        }
    }

    pub fn construction_index(
        &self,
        prefix: &[u8],
        scope_backlink: &[u8; 11],
        scope_record_index: u32,
    ) -> Option<u32> {
        let reference_offset = self
            .construction_reference
            .checked_sub(short::ZERO_PREFIX)?;
        let suffix_offset = reference_offset.checked_add(scope_backlink.len())?;
        let marker = match self.prefix_marker {
            Some(at) => Some(at.checked_sub(short::ZERO_PREFIX)?),
            None => None,
        };
        if prefix
            .get(..reference_offset)?
            .iter()
            .enumerate()
            .any(|(at, byte)| *byte != u8::from(marker == Some(at)))
            || !self.admits_suffix(prefix.get(suffix_offset..)?)
            || local_reference_target(scope_backlink, 0, false) != Some(scope_record_index)
        {
            return None;
        }
        local_reference_target(prefix, reference_offset, false).filter(|index| *index != 0)
    }

    pub fn matches_offsets(&self, frame: &DesignJointOriginTransform) -> bool {
        self.start.checked_add(u64_from_index(self.matrix))
            == Some(frame.joint_origin_transform_offset)
            && frame.reference.as_ref().is_some_and(|reference| {
                reference.joint_origin_reference != 0
                    && self
                        .construction_reference
                        .checked_add(1)
                        .and_then(|off| self.start.checked_add(u64_from_index(off)))
                        == Some(reference.joint_origin_reference_offset)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::DirectJointOriginCarrier;
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::{Located, ReferenceRun};

    const SCOPE: u32 = 11;
    const IDENTITY_OMISSION: usize = 128;

    fn scope() -> DesignParameterScope {
        let mut scope = DesignParameterScope::try_empty(
            "f3d:test:design-parameter-scope#11",
            DesignFeatureKind::JointOrigin,
            SCOPE,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.reference_members = ReferenceRun::located(vec![Located {
                    value: SCOPE + 1,
                    offset: 14,
                }]);
            })
            .unwrap();
        scope
    }

    fn frame(length: usize, value_count: usize, owners: u32, inputs: u32) -> Vec<u8> {
        let mut frame = [0_u8; 377][..length].to_vec();
        frame[value_count..value_count + 4].copy_from_slice(&owners.to_le_bytes());
        frame[value_count + 4..value_count + 8].copy_from_slice(&inputs.to_le_bytes());
        for input in 0..usize::try_from(inputs).unwrap() {
            let at = value_count + 8 + 11 * input;
            frame[at] = 1;
            frame[at + 1..at + 5].copy_from_slice(&77_u32.to_le_bytes());
        }
        frame
    }

    #[test]
    fn a_carrier_without_scalar_owners_stores_a_zero_owner_count_and_its_inputs() {
        let scope = scope();
        for (inputs, full) in [(1, 344), (2, 355), (3, 366), (4, 377)] {
            for (length, value_count, is_identity) in [
                (full, 237, false),
                (full - IDENTITY_OMISSION, 237 - IDENTITY_OMISSION, true),
            ] {
                let carriers = DirectJointOriginCarrier::for_scope(&scope, length);
                let [carrier] = carriers.as_slice() else {
                    panic!("one form of {length} bytes, found {}", carriers.len())
                };
                assert_eq!(carrier.is_identity, is_identity);
                assert_eq!(carrier.scope_backlink, length - 11);
                assert!(carrier.admits_inputs(&frame(length, value_count, 0, inputs)));
                assert!(!carrier.admits_inputs(&frame(length, value_count, 4, inputs)));
                assert!(!carrier.admits_inputs(&frame(length, value_count, 0, inputs - 1)));
                assert!(!carrier.admits_inputs(&frame(length, value_count, 0, inputs + 1)));
                let mut unmarked = frame(length, value_count, 0, inputs);
                unmarked[value_count + 8] = 0;
                assert!(!carrier.admits_inputs(&unmarked));
            }
        }
        for length in [333, 333 - IDENTITY_OMISSION] {
            assert!(DirectJointOriginCarrier::for_scope(&scope, length).is_empty());
        }
    }
}
