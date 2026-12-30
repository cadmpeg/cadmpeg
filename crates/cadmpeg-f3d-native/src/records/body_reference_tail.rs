// SPDX-License-Identifier: Apache-2.0
//! Independent counted reference runs in whole-body serialization tails.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use serde::{Deserialize, Serialize};

use crate::records::identity::{EncodedDesignReference, Located};

cadmpeg_core::named_optional_field!(deserialize_extra_zero, Located<u32>, "extra_zero");

pub type BodyTailReference = EncodedDesignReference;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignBodyReferenceTailWire",
    into = "DesignBodyReferenceTailWire"
)]
pub struct DesignBodyReferenceTail {
    pub id: String,
    pub record_index: u64,
    pub byte_offset: u64,
    pub serialization_form: Located<u32>,
    pub first_count_offset: u64,
    pub first_references: Vec<BodyTailReference>,
    pub second_count_offset: u64,
    pub second_references: Vec<BodyTailReference>,
    pub extra_zero: Option<Located<u32>>,
    pub trailing_form: Located<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignBodyReferenceTailWire {
    pub id: String,
    pub record_index: u64,
    pub byte_offset: u64,
    pub serialization_form: Located<u32>,
    pub first_count_offset: u64,
    pub first_references: Vec<BodyTailReference>,
    pub second_count_offset: u64,
    pub second_references: Vec<BodyTailReference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extra_zero"
    )]
    pub extra_zero: Option<Located<u32>>,
    pub trailing_form: Located<u32>,
}

fn run_end(count_offset: u64, references: &[BodyTailReference]) -> Result<u64, String> {
    u32::try_from(references.len()).map_err(|_| "body-tail reference count exceeds u32")?;
    let mut expected = count_offset
        .checked_add(4)
        .ok_or("body-tail reference count offset overflows")?;
    for reference in references {
        if reference.offset != expected {
            return Err("body-tail reference locations are not contiguous".into());
        }
        expected = reference
            .end()
            .ok_or("body-tail reference extent overflows")?;
    }
    Ok(expected)
}

impl TryFrom<DesignBodyReferenceTailWire> for DesignBodyReferenceTail {
    type Error = String;

    fn try_from(wire: DesignBodyReferenceTailWire) -> Result<Self, Self::Error> {
        if wire.record_index == 0
            || wire.serialization_form.offset <= wire.byte_offset
            || wire.serialization_form.offset.checked_add(4) != Some(wire.first_count_offset)
            || run_end(wire.first_count_offset, &wire.first_references)? != wire.second_count_offset
        {
            return Err("body-tail first run disagrees with its frame".into());
        }
        let mut end = run_end(wire.second_count_offset, &wire.second_references)?;
        if let Some(extra) = wire.extra_zero {
            if extra.value != 0 || extra.offset != end || wire.trailing_form.value != 9 {
                return Err("body-tail extra zero disagrees with its frame".into());
            }
            end = end
                .checked_add(4)
                .ok_or("body-tail extra-zero extent overflows")?;
        }
        if wire.trailing_form.offset != end
            || wire.trailing_form.offset.checked_add(4).is_none()
            || !matches!(wire.trailing_form.value, 8 | 9)
        {
            return Err("body-tail trailing form disagrees with its frame".into());
        }
        Ok(Self {
            id: wire.id,
            record_index: wire.record_index,
            byte_offset: wire.byte_offset,
            serialization_form: wire.serialization_form,
            first_count_offset: wire.first_count_offset,
            first_references: wire.first_references,
            second_count_offset: wire.second_count_offset,
            second_references: wire.second_references,
            extra_zero: wire.extra_zero,
            trailing_form: wire.trailing_form,
        })
    }
}

impl From<DesignBodyReferenceTail> for DesignBodyReferenceTailWire {
    fn from(value: DesignBodyReferenceTail) -> Self {
        Self {
            id: value.id,
            record_index: value.record_index,
            byte_offset: value.byte_offset,
            serialization_form: value.serialization_form,
            first_count_offset: value.first_count_offset,
            first_references: value.first_references,
            second_count_offset: value.second_count_offset,
            second_references: value.second_references,
            extra_zero: value.extra_zero,
            trailing_form: value.trailing_form,
        }
    }
}
