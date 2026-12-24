// SPDX-License-Identifier: Apache-2.0
//! The word after a class tag of an MFC `CArchive` stream, by which a scan
//! without a rule for the body decides whether the tag opens an object
//! (`docs/formats/sldprt.md` §2.2).

use cadmpeg_core::decode::View;

use crate::framed_string::MARKER as STRING_MARKER;

/// Bit 15 of a class tag word, set over the class's map index.
pub(crate) const CLASS_TAG_BIT: u16 = 0x8000;

/// The word that opens a long class tag or a long back-reference; a u32
/// follows it.
pub(crate) const LONG_TAG_WORD: u16 = 0x7fff;

/// The bit of that u32 that a long class tag sets.
pub(crate) const LONG_CLASS_TAG_BIT: u32 = 0x8000_0000;

/// A word at or above this value, without bit 15, is data inside a body.
const DATA_WORD_FLOOR: u16 = 0x1000;

/// What the word at an offset looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    /// End of the payload.
    End,
    /// `ff ff`.
    Declaration,
    /// `ff fe ff`.
    String,
    /// Bit 15 set: a class tag.
    Tag,
    /// Below `0x1000`: a null pointer, a back-reference, a count or a flag.
    Small,
    /// Anything else: data inside a body.
    Data,
}

/// The kind of the word at `at`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_classified_by_their_first_bytes() {
        assert_eq!(word_at(&[0xff, 0xff], 0), Word::Declaration);
        assert_eq!(word_at(&[0xff, 0xfe, 0xff], 0), Word::String);
        assert_eq!(word_at(&[0x04, 0x80], 0), Word::Tag);
        assert_eq!(word_at(&[0xff, 0x0f], 0), Word::Small);
        assert_eq!(word_at(&[0x34, 0x12], 0), Word::Data);
        assert_eq!(word_at(&[0x34], 0), Word::End);
    }
}
