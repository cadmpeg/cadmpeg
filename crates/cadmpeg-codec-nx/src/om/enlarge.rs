// SPDX-License-Identifier: Apache-2.0
//! Exact ENLARGE construction prefix, independent of authored surface roles.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::operation_record::OperationPayload;
use super::reference_index::{FeatureReferenceToken, PayloadIndexToken};
use super::scalar::{PayloadScalarAtom, PayloadScalarEncoding};
use std::num::NonZeroU8;

pub(crate) const PARAMETER_CLASS: &str = "UGS::MODIFYSRF_isotrim_parms";
const SCALAR_PREFIX: [u8; 15] = [0, 0, 0, 0, 0, 0, 0xff, 0, 5, 2, 0xa0, 0x4c, 0x4a, 1, 5];
const REFERENCE_PREFIX: [u8; 4] = [1, 3, 8, 2];
const SUFFIX: [u8; 13] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EnlargeEnvelope {
    pub(crate) parameter_class_index: NonZeroU8,
    pub(crate) references: [PayloadIndexToken; 6],
    pub(crate) middle: FeatureReferenceToken,
    pub(crate) scalars: [PayloadScalarAtom; 4],
}

impl EnlargeEnvelope {
    pub(crate) fn byte_len(&self) -> usize {
        [
            5_usize,
            self.references.iter().map(|r| r.raw().len()).sum::<usize>(),
            self.middle.raw().len(),
            SCALAR_PREFIX.len(),
            self.scalars.iter().map(|s| s.raw().len()).sum::<usize>(),
            REFERENCE_PREFIX.len(),
            SUFFIX.len(),
        ]
        .into_iter()
        .sum()
    }

    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        if record.name() != "ENLARGE" {
            return None;
        }
        let bytes = record.payload();
        let parameter_class_index = NonZeroU8::new(*bytes.first()?)?;
        if bytes.get(1..5) != Some(&[0, 0, 1, 0]) {
            return None;
        }
        let mut at = 5_usize;
        let head: [PayloadIndexToken; 2] =
            super::read_fixed_array(bytes, &mut at, |bytes, offset| {
                let token = PayloadIndexToken::read(bytes.get(offset..)?)?;
                Some((token, token.raw().len()))
            })?;
        let middle = FeatureReferenceToken::read(bytes.get(at..)?)?;
        at = at.checked_add(middle.raw().len())?;
        let scalar_prefix_end = at.checked_add(SCALAR_PREFIX.len())?;
        if bytes.get(at..scalar_prefix_end) != Some(&SCALAR_PREFIX) {
            return None;
        }
        at = scalar_prefix_end;
        let scalars: [PayloadScalarAtom; 4] =
            super::read_fixed_array(bytes, &mut at, |bytes, offset| {
                let scalar = PayloadScalarAtom::read(bytes.get(offset..)?)?;
                if scalar.encoding() == PayloadScalarEncoding::Binary32 {
                    return None;
                }
                Some((scalar, scalar.raw().len()))
            })?;
        let ref_prefix_end = at.checked_add(REFERENCE_PREFIX.len())?;
        if bytes.get(at..ref_prefix_end) != Some(&REFERENCE_PREFIX) {
            return None;
        }
        at = ref_prefix_end;
        let tail: [PayloadIndexToken; 4] =
            super::read_fixed_array(bytes, &mut at, |bytes, offset| {
                let token = PayloadIndexToken::read(bytes.get(offset..)?)?;
                Some((token, token.raw().len()))
            })?;
        let references = [head[0], head[1], tail[0], tail[1], tail[2], tail[3]];
        let suffix_end = at.checked_add(SUFFIX.len())?;
        if bytes.get(at..suffix_end) != Some(&SUFFIX) {
            return None;
        }
        Some(Self {
            parameter_class_index,
            references,
            middle,
            scalars,
        })
    }
}
