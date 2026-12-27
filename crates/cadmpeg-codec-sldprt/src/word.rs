// SPDX-License-Identifier: Apache-2.0
//! The words that open the objects of an MFC `CArchive` stream, and the word after a class tag, by which a scan
//! without a rule for the body decides whether the tag opens an object
//! (`docs/formats/sldprt.md` §2.2).

use cadmpeg_core::decode::View;

use crate::framed_string::MARKER as STRING_MARKER;

pub(crate) const CLASS_TAG_BIT: u16 = 0x8000;

pub(crate) const LONG_TAG_WORD: u16 = 0x7fff;

pub(crate) const LONG_CLASS_TAG_BIT: u32 = 0x8000_0000;

/// Whether `w` can open an object: the first word of a declaration, of a class tag or of its long form.
pub(crate) fn tagword(w: u16) -> bool {
    w == LONG_TAG_WORD || w & CLASS_TAG_BIT != 0
}

/// A word at or above this value, without bit 15, is data inside a body.
const DATA_WORD_FLOOR: u16 = 0x1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    End,
    /// `ff ff`.
    Declaration,
    /// `ff fe ff`.
    String,
    Tag,
    /// Below `0x1000`: a null pointer, a back-reference, a count or a flag.
    Small,
    Data,
}

pub(crate) fn word_at(payload: &[u8], at: usize) -> Word {
    let Some(word) = View::u16_le_at(payload, at) else {
        return Word::End;
    };
    if word == u16::MAX {
        Word::Declaration
    } else if payload.get(at..at + STRING_MARKER.len()) == Some(&STRING_MARKER[..]) {
        Word::String
    } else if word & CLASS_TAG_BIT != 0 {
        Word::Tag
    } else if word < DATA_WORD_FLOOR {
        Word::Small
    } else {
        Word::Data
    }
}
