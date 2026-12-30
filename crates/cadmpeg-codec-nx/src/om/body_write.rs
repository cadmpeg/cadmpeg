// SPDX-License-Identifier: Apache-2.0
//! Exact body-write relation tokens and immutable frame positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::state_index::StateIndexToken;
use std::num::NonZeroU8;

pub(crate) const BODY_IMAGE_CLASS: &str = "UGS::CM_BREF_DATA";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BodyWriteIndex(StateIndexToken);

impl BodyWriteIndex {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let token = StateIndexToken::read_at(bytes, 0)?;
        let canonical = matches!(
            (token.value(), token.raw()),
            (0..=0x7f, [_])
                | (0x80..=0xfff, [0x80..=0x8f, _])
                | (0x1000..=0xffff, [0x90, _, _])
                | (_, [0xa0..=0xaf | 0xf1, _, _])
        );
        canonical.then_some(Self(token))
    }
    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read(raw),
            |t| t.raw().len() == raw.len() && t.value() == value,
            "invalid body-write reference token",
            "body-write index/raw token: value or width mismatch",
        )
    }
    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }
    pub(crate) fn raw(&self) -> &[u8] {
        self.0.raw()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BodyWriteFrame<O> {
    body_identity: u8,
    group_node: BodyWriteIndex,
    endpoint_class_index: NonZeroU8,
    body_image: BodyWriteIndex,
    group_node_offset: O,
    body_image_offset: O,
    position: BodyWritePosition<O>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyWritePosition<O> {
    Nested(O),
    Listed { body: O, image: O, byte_len: u32 },
}

impl<O> BodyWriteFrame<O> {
    pub(crate) fn body_identity(&self) -> u8 {
        self.body_identity
    }
    pub(crate) fn group_node(&self) -> BodyWriteIndex {
        self.group_node
    }
    pub(crate) fn endpoint_class_index(&self) -> NonZeroU8 {
        self.endpoint_class_index
    }
    pub(crate) fn selects_body_image_class(&self, classes: &[super::TypeDefinition<'_>]) -> bool {
        usize::from(self.endpoint_class_index.get())
            .checked_sub(1_usize)
            .and_then(|idx| classes.get(idx))
            .is_some_and(|class| class.name == BODY_IMAGE_CLASS)
    }
    pub(crate) fn body_image(&self) -> BodyWriteIndex {
        self.body_image
    }
    pub(crate) fn byte_len(&self) -> u32 {
        match self.position {
            BodyWritePosition::Nested(_) => [
                9_u32,
                u32::from(self.group_node.0.byte_len()),
                u32::from(self.body_image.0.byte_len()),
            ]
            .into_iter()
            .sum(),
            BodyWritePosition::Listed { byte_len, .. } => byte_len,
        }
    }
}

impl<O: Copy> BodyWriteFrame<O> {
    pub(crate) fn offset(&self) -> O {
        match self.position {
            BodyWritePosition::Nested(offset) => offset,
            BodyWritePosition::Listed { body, .. } => body,
        }
    }
    pub(crate) fn group_node_offset(&self) -> O {
        self.group_node_offset
    }
    pub(crate) fn body_image_offset(&self) -> O {
        self.body_image_offset
    }
}

macro_rules! positioned_frame {
    ($offset:ty) => {
        impl BodyWriteFrame<$offset> {
            pub(crate) fn new(
                body_identity: u8,
                group_node: BodyWriteIndex,
                endpoint_class_index: NonZeroU8,
                body_image: BodyWriteIndex,
                offset: $offset,
            ) -> Option<Self> {
                let group_node_offset = offset.checked_add(3)?;
                let body_image_offset = offset
                    .checked_add(8)?
                    .checked_add(<$offset>::from(group_node.0.byte_len()))?;
                let frame = Self {
                    body_identity,
                    group_node,
                    endpoint_class_index,
                    body_image,
                    group_node_offset,
                    body_image_offset,
                    position: BodyWritePosition::Nested(offset),
                };
                offset.checked_add(<$offset>::try_from(frame.byte_len()).ok()?)?;
                Some(frame)
            }
            pub(crate) fn listed(
                body_identity: u8,
                group_node: BodyWriteIndex,
                endpoint_class_index: NonZeroU8,
                body_image: BodyWriteIndex,
                body: $offset,
                image: $offset,
            ) -> Option<Self> {
                let group_node_offset = body.checked_add(1)?;
                let minimum = body
                    .checked_add(6)?
                    .checked_add(<$offset>::from(group_node.0.byte_len()))?;
                if image < minimum {
                    return None;
                }
                let end = image
                    .checked_add(1)?
                    .checked_add(<$offset>::from(body_image.0.byte_len()))?;
                let byte_len = u32::try_from(end.checked_sub(body)?).ok()?;
                Some(Self {
                    body_identity,
                    group_node,
                    endpoint_class_index,
                    body_image,
                    group_node_offset,
                    body_image_offset: image,
                    position: BodyWritePosition::Listed {
                        body,
                        image,
                        byte_len,
                    },
                })
            }
        }
    };
}
positioned_frame!(usize);
positioned_frame!(u64);

impl BodyWriteFrame<usize> {
    pub(super) fn end_offset(&self) -> usize {
        match self.position {
            BodyWritePosition::Nested(offset) => [
                offset,
                9_usize,
                usize::from(self.group_node.0.byte_len()),
                usize::from(self.body_image.0.byte_len()),
            ]
            .into_iter()
            .sum(),
            BodyWritePosition::Listed { image, .. } => {
                [image, 1_usize, usize::from(self.body_image.0.byte_len())]
                    .into_iter()
                    .sum()
            }
        }
    }
    pub(crate) fn relocated(self, base: u64) -> Option<BodyWriteFrame<u64>> {
        let offset = base.checked_add(cadmpeg_core::decode::u64_from_index(self.offset()))?;
        match self.position {
            BodyWritePosition::Nested(_) => BodyWriteFrame::<u64>::new(
                self.body_identity,
                self.group_node,
                self.endpoint_class_index,
                self.body_image,
                offset,
            ),
            BodyWritePosition::Listed { image, .. } => BodyWriteFrame::<u64>::listed(
                self.body_identity,
                self.group_node,
                self.endpoint_class_index,
                self.body_image,
                offset,
                base.checked_add(cadmpeg_core::decode::u64_from_index(image))?,
            ),
        }
    }
}
