// SPDX-License-Identifier: Apache-2.0
//! Optional counted state bytes of a leading SWP104 branch.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Swp104StateLane {
    witnessed_bytes: Option<Vec<u8>>,
    witnessed_count: Option<u8>,
}

impl Swp104StateLane {
    pub(crate) fn from_parts(count: Option<u8>, bytes: Vec<u8>) -> Result<Self, &'static str> {
        match count {
            None if bytes == [0; 5] => Ok(Self { witnessed_bytes: None, witnessed_count: None }),
            Some(count) if count >= 2 && bytes.len().checked_sub(3) == Some(usize::from(count)) => {
                Ok(Self { witnessed_bytes: Some(bytes), witnessed_count: Some(count) })
            }
            _ => Err("state_lane must contain five zero bytes without witnessed_count, or witnessed_count plus three bytes with a count of at least two"),
        }
    }

    pub(crate) fn witnessed_count(&self) -> Option<u8> {
        self.witnessed_count
    }

    pub(crate) fn byte_len(&self) -> usize {
        [
            self.bytes().len(),
            if self.witnessed_bytes.is_some() { 2 } else { 0 },
        ]
        .into_iter()
        .sum()
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.witnessed_bytes.as_deref().unwrap_or(&[0; 5])
    }
}
