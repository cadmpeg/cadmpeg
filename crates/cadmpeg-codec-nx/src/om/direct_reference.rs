// SPDX-License-Identifier: Apache-2.0
//! Exact direct operation reference fields and their derived positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::reference_index::CanonicalFeatureReferenceToken;
use crate::om::operation_record::OperationPayload;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReferenceFieldKind {
    Tagged17,
    DataBlock03,
}

impl ReferenceFieldKind {
    pub(crate) fn from_tag(tag: Option<u8>) -> Result<Self, &'static str> {
        match tag {
            None => Ok(Self::DataBlock03),
            Some(0x17) => Ok(Self::Tagged17),
            _ => Err("tag: unsupported direct reference field"),
        }
    }
    pub(crate) fn tag(self) -> Option<u8> {
        match self {
            Self::Tagged17 => Some(0x17),
            Self::DataBlock03 => None,
        }
    }
    fn prefix(self) -> [u8; 3] {
        match self {
            Self::Tagged17 => [1, 2, 0x17],
            Self::DataBlock03 => [1, 2, 3],
        }
    }
    fn suffix(self) -> &'static [u8] {
        match self {
            Self::Tagged17 => &[0xff, 0x80, 0, 0, 2],
            Self::DataBlock03 => &[1, 0, 0, 0, 0, 0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirectReferenceFrame<O> {
    kind: ReferenceFieldKind,
    object: CanonicalFeatureReferenceToken,
    offset: O,
    object_offset: O,
}

impl<O> DirectReferenceFrame<O> {
    pub(crate) fn kind(&self) -> ReferenceFieldKind {
        self.kind
    }
    pub(crate) fn object(&self) -> CanonicalFeatureReferenceToken {
        self.object
    }
    pub(crate) fn byte_len(&self) -> u8 {
        [
            3_u8,
            self.object.byte_len(),
            match self.kind {
                ReferenceFieldKind::Tagged17 => 5_u8,
                ReferenceFieldKind::DataBlock03 => 6_u8,
            },
        ]
        .into_iter()
        .sum()
    }
}

impl<O: Copy> DirectReferenceFrame<O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn object_offset(&self) -> O {
        self.object_offset
    }
}

macro_rules! positioned_frame {
    ($offset:ty) => {
        impl DirectReferenceFrame<$offset> {
            pub(crate) fn new(
                kind: ReferenceFieldKind,
                object: CanonicalFeatureReferenceToken,
                offset: $offset,
            ) -> Option<Self> {
                let object_offset = offset.checked_add(3)?;
                let frame = Self {
                    kind,
                    object,
                    offset,
                    object_offset,
                };
                offset.checked_add(<$offset>::from(frame.byte_len()))?;
                Some(frame)
            }
        }
    };
}
positioned_frame!(usize);
positioned_frame!(u64);

pub(crate) fn operation_reference_fields(
    record: OperationPayload<'_>,
    kind: ReferenceFieldKind,
) -> Vec<DirectReferenceFrame<usize>> {
    let prefix = kind.prefix();
    let mut fields = Vec::new();
    for marker in super::scan::prefix_matches(record.payload(), &prefix) {
        let Some(token) = marker.checked_add(prefix.len()) else {
            continue;
        };
        let Some(object) = record
            .payload()
            .get(token..)
            .and_then(CanonicalFeatureReferenceToken::read)
        else {
            continue;
        };
        let Some(end) = token.checked_add(object.raw().len()) else {
            continue;
        };
        let Some(suffix_end) = end.checked_add(kind.suffix().len()) else {
            continue;
        };
        if record.payload().get(end..suffix_end) != Some(kind.suffix()) {
            continue;
        }
        let Some(frame) = record
            .payload_offset()
            .checked_add(marker)
            .and_then(|offset| DirectReferenceFrame::<usize>::new(kind, object, offset))
        else {
            continue;
        };
        fields.push(frame);
    }
    fields
}
