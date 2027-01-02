// SPDX-License-Identifier: Apache-2.0
//! The counted record behind the HEADER directory (`siemens_nx.md` §2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::layout::part_header_record as record;

/// Mark of a part that was made from a part family.
const MADE_FROM_FAMILY: u16 = 0x0100;
/// Mark of a part that holds a part family.
const HOLDS_FAMILY: u16 = 0x0080;

/// The letters for which the record has room.
const DESCRIPTION_ROOM: usize = 132;

/// The description of a part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Description {
    None,
    Ascii(String),
    /// A text with letters behind ASCII, whose encoding the record does not
    /// state. It is read as Windows-1252.
    Windows1252(String),
    /// A record, a length, or a letter without a reading.
    Unread,
}

/// What the record states about the part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartHeader {
    marks: u16,
    pub(crate) status: u16,
    pub(crate) description: Description,
}

impl PartHeader {
    /// Reads the record from its word count. A record of another length has no
    /// reading. `None` for a record without words.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let word = |offset| View::u16_le_at(bytes, offset);
        match word(record::WORD_COUNT)? {
            0 => return None,
            record::WORD_COUNT_VALUE => {}
            _ => {
                return Some(Self {
                    marks: 0,
                    status: 0,
                    description: Description::Unread,
                })
            }
        }
        bytes.get(..record::LEN)?;
        let length = usize::from(word(record::DESCRIPTION_LENGTH)?);
        let room = bytes.get(record::DESCRIPTION..)?.get(..DESCRIPTION_ROOM)?;
        Some(Self {
            marks: word(record::MARKS)?,
            status: word(record::STATUS)?,
            description: description(room, length),
        })
    }

    pub(crate) fn made_from_family(&self) -> bool {
        self.marks & MADE_FROM_FAMILY != 0
    }

    pub(crate) fn holds_family(&self) -> bool {
        self.marks & HOLDS_FAMILY != 0
    }
}

fn description(room: &[u8], length: usize) -> Description {
    let Some(text) = room.get(..length) else {
        return Description::Unread;
    };
    if text.is_empty() {
        return Description::None;
    }
    let letters = text
        .iter()
        .map(|byte| cadmpeg_core::text::windows_1252_defined(*byte))
        .collect::<Option<String>>()
        .filter(|letters| !letters.chars().any(char::is_control));
    match letters {
        Some(letters) if text.is_ascii() => Description::Ascii(letters),
        Some(letters) => Description::Windows1252(letters),
        None => Description::Unread,
    }
}

#[cfg(test)]
mod tests;
