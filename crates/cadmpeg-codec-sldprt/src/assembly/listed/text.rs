// SPDX-License-Identifier: Apache-2.0
//! Framed strings and object tags of the streams that hold component records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::declaration::declaration_at;
use crate::framed_string::text_at;
use crate::layout::mfc_new_class_header as header;
use crate::word::{CLASS_TAG_BIT, LONG_CLASS_TAG_BIT, LONG_TAG_WORD};
use cadmpeg_core::mfc_string::text_range;

/// The longest class name that is looked for before an object.
const LONGEST_CLASS_NAME: usize = 64;
/// The longest name or path that is read, in UTF-16 code units.
const LONGEST_TEXT: usize = 1024;

/// The framed string at `at` and its end. Its bytes are charged before they
/// are decoded, so that bytes that are no text cost the same as text.
pub(super) fn text(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    at: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    const LONGEST_TEXT_BYTES: usize = LONGEST_TEXT * 2;
    let Some(range) = text_range(payload, at).filter(|range| range.len() <= LONGEST_TEXT_BYTES)
    else {
        return Ok(None);
    };
    ctx.retain_bytes(
        u64_from_index(range.len()),
        "read SolidWorks component string",
    )?;
    Ok(text_at(payload, at))
}

pub(super) fn has(payload: &[u8], at: usize, bytes: &[u8]) -> bool {
    payload
        .get(at..)
        .is_some_and(|rest| rest.starts_with(bytes))
}

/// What stands where a stream writes an object (`docs/formats/sldprt.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tag<'a> {
    /// A new object of a class that the stream declares here.
    Declaration(&'a str),
    /// A new object of the class with this number.
    Class(u32),
    /// The object with this number, `0` for none.
    Object(u32),
}

impl Tag<'_> {
    /// Whether a new object starts here that can be of `class`. A class number
    /// does not tell the name.
    pub(super) fn opens(self, class: &str) -> bool {
        match self {
            Self::Declaration(name) => name == class,
            Self::Class(_) => true,
            Self::Object(_) => false,
        }
    }
}

/// The class tag that ends at `end` and its start.
pub(super) fn tag_before(payload: &[u8], end: usize) -> Option<(Tag<'_>, usize)> {
    const LONG_TAG_LEN: usize = size_of::<u16>() + size_of::<u32>();
    const MIN_DECL_LEN: usize = header::LEN + 1;
    // resource-cap: MAX_DECL_LEN = N
    const MAX_DECL_LEN: usize = header::LEN + LONGEST_CLASS_NAME;
    let ends = |start: usize| {
        let (tag, after) = tag(payload, start)?;
        (after == end && !matches!(tag, Tag::Object(_))).then_some((tag, start))
    };
    (MIN_DECL_LEN..=MAX_DECL_LEN)
        .chain([LONG_TAG_LEN, size_of::<u16>()])
        .find_map(|len| ends(end.checked_sub(len)?))
}

/// The tag at `at` and its end.
pub(super) fn tag(payload: &[u8], at: usize) -> Option<(Tag<'_>, usize)> {
    let word = View::u16_le_at(payload, at)?;
    let short = at.checked_add(size_of::<u16>())?;
    if word == u16::MAX {
        let declaration = declaration_at(payload, at)?;
        return Some((Tag::Declaration(declaration.name), declaration.body()?));
    }
    if word == LONG_TAG_WORD {
        let long = View::u32_le_at(payload, short)?;
        let end = short.checked_add(size_of::<u32>())?;
        let number = long & !LONG_CLASS_TAG_BIT;
        return Some(if long == number {
            (Tag::Object(number), end)
        } else {
            (Tag::Class(number), end)
        });
    }
    let number = u32::from(word & !CLASS_TAG_BIT);
    Some(if word & CLASS_TAG_BIT == 0 {
        (Tag::Object(number), short)
    } else {
        (Tag::Class(number), short)
    })
}
