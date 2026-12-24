// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::bytes::local_reference_target;
use crate::layout::{
    coordinate_system_direct_carrier_v16 as coordinate_system,
    joint_origin_direct_carrier_369 as short, joint_origin_direct_carrier_391 as long,
    joint_origin_direct_carrier_412 as extended, joint_origin_direct_carrier_v16 as counted,
    joint_origin_identity_carrier_v16 as identity, joint_origin_scope_carrier_separation,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope,
};

/// The registered type of a `JointOrigin` scope and its version.
const JOINT_ORIGIN_TYPE: (&str, u32) = ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2);
/// The registered type of a `CoordinateSystem` scope and its version.
const COORDINATE_SYSTEM_TYPE: (&str, u32) = ("4AE62DA3-1846-4C99-8B7F-41F09A397353", 0);
const PLACEMENT_TYPE_GUID: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
/// One marked input reference is as wide as the marked scope backlink that
/// ends the carrier.
const INPUT_REFERENCE_LEN: usize = counted::LEN - counted::SCOPE_BACKLINK;
/// The input counts of a version-16 carrier whose frame the decoder reads.
const INPUT_COUNTS: std::ops::RangeInclusive<u32> = 1..=4;
/// The input counts of the 399- and 421-byte carriers, whose length and
/// registered type select the frame without a check of the input run.
const LENGTH_SELECTED_COUNTS: [u32; 2] = [2, 4];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointOriginCarrierEvidence {
    pub(crate) frame_length: u64,
    pub(crate) prefix: NativeBytes,
    pub(crate) scope_backlink: NativeBytes<[u8; 11]>,
}

impl DesignJointOriginCarrierEvidence {
    /// Whether the stored prefix holds the identity marker of a carrier
    /// without a matrix.
    pub(crate) fn stores_identity_marker(&self) -> bool {
        self.prefix
            .get(identity::IDENTITY_MARKER - short::ZERO_PREFIX)
            .is_some_and(|marker| *marker == 1)
    }
}

pub(crate) struct DirectJointOriginCarrier {
    pub(crate) record_index: u32,
    pub(crate) start: u64,
    pub(crate) length: usize,
    /// The offset of the solved frame: of its matrix, or of the identity
    /// marker of a form without one.
    pub(crate) matrix: usize,
    pub(crate) scope_backlink: usize,
    pub(crate) construction_reference: usize,
    pub(crate) reference_suffix: &'static [u8],
    /// Whether the flip byte and the identity marker follow the suffix. The
    /// solved frame is the flipped frame.
    stores_flip: bool,
    /// Whether the identity marker stands in place of the matrix.
    pub(crate) is_identity: bool,
    prefix_marker: Option<usize>,
    /// The input count that `admits_inputs` checks; `None` for a form whose
    /// input run is unchecked.
    inputs: Option<u32>,
    /// The offset of the input count. The first input reference follows it.
    input_count: usize,
    scope_type: (&'static str, u32),
    version: u32,
}

impl DirectJointOriginCarrier {
    /// The carrier forms of `length` bytes that the first reference of
    /// `scope` can name.
    pub(crate) fn for_scope(scope: &DesignParameterScope, length: usize) -> Vec<Self> {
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
                    .filter(|carrier| carrier.length == length)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The index and start of the carrier that the first reference of `scope`
    /// names.
    pub(crate) fn location(scope: &DesignParameterScope) -> Option<(u32, u64)> {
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
            scope_backlink: short::SCOPE_BACKLINK,
            construction_reference: short::CONSTRUCTION_REFERENCE,
            reference_suffix: &short::ZERO_AFTER_REFERENCE_VALUE,
            stores_flip: false,
            is_identity: false,
            prefix_marker: None,
            inputs: None,
            input_count: counted::INPUT_COUNT,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 6,
        };
        let long = Self {
            length: long::LEN,
            matrix: long::MATRIX,
            scope_backlink: long::SCOPE_BACKLINK,
            ..short
        };
        let extended = Self {
            record_index,
            start,
            length: extended::LEN,
            matrix: extended::MATRIX,
            scope_backlink: extended::SCOPE_BACKLINK,
            construction_reference: extended::CONSTRUCTION_REFERENCE,
            reference_suffix: &extended::REFERENCE_SUFFIX_VALUE,
            stores_flip: false,
            is_identity: false,
            prefix_marker: None,
            inputs: None,
            input_count: counted::INPUT_COUNT,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 8,
        };
        Some([short, long, extended])
    }

    /// The version-16 carrier of `length` bytes, whose input run holds one
    /// reference per 11 bytes beyond the one-input form, for each count in `INPUT_COUNTS`.
    fn counted(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let (record_index, start) = Self::location(scope)?;
        let extra = length.checked_sub(counted::LEN)?;
        if extra % INPUT_REFERENCE_LEN != 0 {
            return None;
        }
        let inputs = u32::try_from(extra / INPUT_REFERENCE_LEN + 1).ok()?;
        if !INPUT_COUNTS.contains(&inputs) {
            return None;
        }
        Some(Self {
            record_index,
            start,
            length,
            matrix: counted::MATRIX,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            construction_reference: counted::CONSTRUCTION_REFERENCE,
            reference_suffix: &counted::REFERENCE_SUFFIX_VALUE,
            stores_flip: true,
            is_identity: false,
            prefix_marker: Some(counted::PREFIX_MARKER),
            inputs: (!LENGTH_SELECTED_COUNTS.contains(&inputs)).then_some(inputs),
            input_count: counted::INPUT_COUNT,
            scope_type: JOINT_ORIGIN_TYPE,
            version: 16,
        })
    }

    /// The version-16 carrier of `length` bytes that stores the identity
    /// marker and no matrix.
    fn identity(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let omitted = counted::INPUT_COUNT - identity::INPUT_COUNT;
        let carrier = Self::counted(scope, length.checked_add(omitted)?)?;
        let extra = carrier.length.checked_sub(counted::LEN)?;
        Some(Self {
            length,
            matrix: identity::IDENTITY_MARKER,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            is_identity: true,
            inputs: u32::try_from(extra / INPUT_REFERENCE_LEN + 1).ok(),
            input_count: identity::INPUT_COUNT,
            ..carrier
        })
    }

    /// The offset after the prefix, which holds the identity marker of a form
    /// that stores one.
    pub(crate) fn prefix_end(&self) -> usize {
        self.matrix + usize::from(self.is_identity)
    }

    /// The version-16 carrier of a `CoordinateSystem` scope: the counted form
    /// with six scalar-owner references before the input count.
    fn coordinate_system(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let shift = coordinate_system::INPUT_COUNT - counted::INPUT_COUNT;
        let carrier = Self::counted(scope, length.checked_sub(shift)?)?;
        let extra = carrier.length.checked_sub(counted::LEN)?;
        Some(Self {
            length,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            reference_suffix: &coordinate_system::REFERENCE_SUFFIX_VALUE,
            stores_flip: false,
            inputs: u32::try_from(extra / INPUT_REFERENCE_LEN + 1).ok(),
            input_count: coordinate_system::INPUT_COUNT,
            scope_type: COORDINATE_SYSTEM_TYPE,
            ..carrier
        })
    }

    /// The `CoordinateSystem` carrier of `length` bytes that stores the
    /// identity marker and no matrix.
    fn coordinate_system_identity(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let omitted = counted::INPUT_COUNT - identity::INPUT_COUNT;
        let carrier = Self::coordinate_system(scope, length.checked_add(omitted)?)?;
        Some(Self {
            length,
            matrix: identity::IDENTITY_MARKER,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            is_identity: true,
            input_count: carrier.input_count - omitted,
            ..carrier
        })
    }

    /// The input count of a `CoordinateSystem` carrier with more than two
    /// inputs.
    pub(crate) fn assumed_inputs(&self) -> Option<u32> {
        self.inputs
            .filter(|inputs| self.scope_type == COORDINATE_SYSTEM_TYPE && *inputs > 2)
    }

    /// Whether `frame` stores the input count that the length of this form
    /// implies, followed by that many marked references to records, for a
    /// form whose input run is checked.
    pub(crate) fn admits_inputs(&self, frame: &[u8]) -> bool {
        self.inputs.is_none_or(|inputs| {
            cadmpeg_core::decode::View::u32_le_at(frame, self.input_count) == Some(inputs)
                && (0..inputs).all(|input| {
                    usize::try_from(input)
                        .ok()
                        .and_then(|input| input.checked_mul(INPUT_REFERENCE_LEN))
                        .and_then(|delta| (self.input_count + size_of::<u32>()).checked_add(delta))
                        .and_then(|at| local_reference_target(frame, at, false))
                        .is_some_and(|index| index != 0)
                })
        })
    }

    /// The records that the input run of the version-16 carrier of `scope`
    /// names, where the run holds a count in `INPUT_COUNTS` and that many
    /// marked references to records.
    pub(crate) fn input_records(scope: &DesignParameterScope, bytes: &[u8]) -> Option<Vec<u32>> {
        let evidence = scope.joint_origin_frame()?.carrier.as_ref()?;
        let length = usize::try_from(evidence.frame_length).ok()?;
        let carrier = Self::for_scope(scope, length).into_iter().find(|carrier| {
            carrier.version == 16 && carrier.is_identity == evidence.stores_identity_marker()
        })?;
        let start = usize::try_from(carrier.start).ok()?;
        let frame = bytes.get(start..start.checked_add(length)?)?;
        let count = cadmpeg_core::decode::View::u32_le_at(frame, carrier.input_count)
            .filter(|count| INPUT_COUNTS.contains(count))?;
        (0..usize::try_from(count).ok()?)
            .map(|input| {
                let at = carrier.input_count + size_of::<u32>() + input * INPUT_REFERENCE_LEN;
                local_reference_target(frame, at, false).filter(|index| *index != 0)
            })
            .collect()
    }

    pub(crate) fn has_registered_types(
        &self,
        scope: &DesignParameterScope,
        types: &std::collections::HashMap<u64, (&str, u32), cadmpeg_ir::index::FastBuildHasher>,
    ) -> bool {
        let matches = |record_index, expected_guid: &str, expected_version| {
            types
                .get(&u64::from(record_index))
                .is_some_and(|(guid, version)| {
                    guid.eq_ignore_ascii_case(expected_guid) && *version == expected_version
                })
        };
        matches(scope.record_index, self.scope_type.0, self.scope_type.1)
            && matches(self.record_index, PLACEMENT_TYPE_GUID, self.version)
    }

    /// Whether `suffix`, the bytes between the construction reference and the
    /// end of the prefix, is the stored suffix. In a form that stores the flip
    /// byte, that byte and the identity marker follow it. In the other forms,
    /// the identity marker is the last byte of the suffix.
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

    pub(crate) fn construction_index(
        &self,
        prefix: &[u8],
        scope_backlink: &[u8; 11],
        scope_record_index: u32,
    ) -> Option<u32> {
        let reference_offset = self.construction_reference - short::ZERO_PREFIX;
        let suffix_offset = reference_offset + scope_backlink.len();
        let marker = self.prefix_marker.map(|at| at - short::ZERO_PREFIX);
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

    pub(crate) fn matches_offsets(&self, frame: &DesignJointOriginTransform) -> bool {
        self.start.checked_add(u64_from_index(self.matrix))
            == Some(frame.joint_origin_transform_offset)
            && frame.reference.as_ref().is_some_and(|reference| {
                reference.joint_origin_reference != 0
                    && self
                        .start
                        .checked_add(u64_from_index(self.construction_reference + 1))
                        == Some(reference.joint_origin_reference_offset)
            })
    }
}
