// SPDX-License-Identifier: Apache-2.0
//! The admission of a string value of a STEP exchange structure.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::part21::strings::{self, DirectText, StringError};

use crate::parse::implementation_level::ImplementationLevel;

// resource-cap: MAX_STORED_STRING_OCTETS = 2
const MAX_STORED_STRING_OCTETS: usize = 32_767;

pub(super) fn decode(input: &[u8], level: ImplementationLevel) -> Result<String, StringError> {
    if input.len() > MAX_STORED_STRING_OCTETS {
        return Err(StringError::new(0, "string exceeds maximum stored length"));
    }
    let direct_text = if level.is_edition3() {
        DirectText::Utf8
    } else {
        DirectText::Latin1
    };
    strings::decode(input, direct_text)
}

#[cfg(test)]
mod tests;
