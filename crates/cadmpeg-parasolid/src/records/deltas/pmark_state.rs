// SPDX-License-Identifier: Apache-2.0
//! Primary PARTITION-mark fields, shared by current and historical nodes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::xmt::NonNullXmt;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

/// One status-free type-4 instance after its schema information.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PmarkState {
    xmt: NonNullXmt,
    preceding: NonZeroU32,
    first_following: NonZeroU32,
    next_sibling: NonZeroU32,
    prev_sibling: NonZeroU32,
    n_new_nodes: u32,
    n_del_nodes: u32,
    n_copy_mod_nodes: u32,
    delta_key: u32,
    delta_is_forward: bool,
    identifier: u32,
}

impl PmarkState {
    pub(crate) fn read(view: &mut View<'_>) -> Option<Self> {
        let xmt = NonNullXmt::try_from(crate::records::positive(view)?.checked_add(1)?).ok()?;
        let preceding = NonZeroU32::new(crate::records::positive(view)?.checked_add(1)?)?;
        let first_following = NonZeroU32::new(crate::records::positive(view)?.checked_add(1)?)?;
        let next_sibling = NonZeroU32::new(crate::records::positive(view)?.checked_add(1)?)?;
        let prev_sibling = NonZeroU32::new(crate::records::positive(view)?.checked_add(1)?)?;
        let n_new_nodes = view.u32_be()?;
        let n_del_nodes = view.u32_be()?;
        let n_copy_mod_nodes = view.u32_be()?;
        let delta_key = view.u32_be()?;
        let delta_is_forward = match view.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let identifier = view.u32_be()?;
        Some(Self {
            xmt,
            preceding,
            first_following,
            next_sibling,
            prev_sibling,
            n_new_nodes,
            n_del_nodes,
            n_copy_mod_nodes,
            delta_key,
            delta_is_forward,
            identifier,
        })
    }

    /// Encoded byte length of the instance, or `None` when a pointer exceeds the encoding range.
    pub fn encoded_len(self) -> Option<u64> {
        [
            u32::from(self.xmt),
            self.preceding.get(),
            self.first_following.get(),
            self.next_sibling.get(),
            self.prev_sibling.get(),
        ]
        .into_iter()
        .try_fold(23_u64, |length, value| {
            if value <= crate::pointer::MAX_VALUE {
                length.checked_add(if value <= 32_767 { 2 } else { 4 })
            } else {
                None
            }
        })
    }

    /// Stream-local node index of the mark.
    #[must_use]
    pub fn xmt(self) -> u32 {
        self.xmt.into()
    }

    /// Node index of the preceding mark, or `None` for the initial mark.
    #[must_use]
    pub fn preceding(self) -> Option<u32> {
        Some(self.preceding.get()).filter(|index| *index != 1)
    }

    /// Node index of the first following mark, or `None` when no mark follows.
    #[must_use]
    pub const fn first_following(self) -> Option<u32> {
        match self.first_following.get() {
            1 => None,
            index => Some(index),
        }
    }

    /// Node index of the next sibling mark sharing `preceding`, or `None`.
    #[must_use]
    pub const fn next_sibling(self) -> Option<u32> {
        match self.next_sibling.get() {
            1 => None,
            index => Some(index),
        }
    }

    /// Node index of the previous sibling mark sharing `preceding`, or `None`.
    #[must_use]
    pub const fn prev_sibling(self) -> Option<u32> {
        match self.prev_sibling.get() {
            1 => None,
            index => Some(index),
        }
    }

    /// Persistent mark identifier, in the domain of WORLD `current_id`.
    #[must_use]
    pub const fn identifier(self) -> u32 {
        self.identifier
    }

    /// Whether the mark's delta runs from its preceding mark to the mark.
    #[must_use]
    pub const fn delta_is_forward(self) -> bool {
        self.delta_is_forward
    }
}
