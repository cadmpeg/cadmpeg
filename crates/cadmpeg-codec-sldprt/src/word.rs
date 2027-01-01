// SPDX-License-Identifier: Apache-2.0
//! The words that open the objects of an MFC `CArchive` stream, and the word after a class tag, by which a scan
//! without a rule for the body decides whether the tag opens an object
//! (`docs/formats/sldprt.md` §2.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

pub(crate) const CLASS_TAG_BIT: u16 = 0x8000;

pub(crate) const LONG_TAG_WORD: u16 = 0x7fff;

pub(crate) const LONG_CLASS_TAG_BIT: u32 = 0x8000_0000;

/// Maximum hop count admitted in an identity reference header.
pub(crate) const REFERENCE_HOP_LIMIT: u32 = 4096;

/// The length of a class tag or a back-reference in its short form.
pub(crate) const TAG_LEN: usize = 2;
/// The length of the long form, a u16 `0x7fff` and a u32.
pub(crate) const LONG_TAG_LEN: usize = 6;

/// A class tag or back-reference: a u16, or u16 `0x7fff` and a u32. The top bit of the number is set in a class tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TagWord {
    /// The number as stored, with its top bit.
    pub(crate) raw: u32,
    /// The number without its top bit.
    pub(crate) index: u32,
    pub(crate) class: bool,
    pub(crate) end: usize,
}

pub(crate) fn tag_at(bytes: &[u8], at: usize) -> Option<TagWord> {
    let word = View::u16_le_at(bytes, at)?;
    let (raw, class_bit, len) = if word == LONG_TAG_WORD {
        let long = View::u32_le_at(bytes, at.checked_add(TAG_LEN)?)?;
        (long, LONG_CLASS_TAG_BIT, LONG_TAG_LEN)
    } else {
        (u32::from(word), u32::from(CLASS_TAG_BIT), TAG_LEN)
    };
    Some(TagWord {
        raw,
        index: raw & !class_bit,
        class: raw & class_bit != 0,
        end: at.checked_add(len)?,
    })
}

/// The map index that the class tag at `at` names, and where the tag ends: a tag with its top bit set that is not the
/// word that opens a declaration.
pub(crate) fn class_tag_at(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let tag = tag_at(bytes, at).filter(|tag| tag.class && tag.raw != u32::from(u16::MAX))?;
    Some((tag.index, tag.end))
}

/// The map index of the class tag that ends at `end`, in either form, and where the tag starts.
pub(crate) fn class_tag_before(bytes: &[u8], end: usize) -> Option<(u32, usize)> {
    [LONG_TAG_LEN, TAG_LEN].into_iter().find_map(|len| {
        let start = end.checked_sub(len)?;
        let (index, stop) = class_tag_at(bytes, start)?;
        (stop == end).then_some((index, start))
    })
}

/// The map index that the back-reference at `at` names, and where the reference ends: a non-zero number with its top
/// bit clear.
pub(crate) fn back_ref_at(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let tag = tag_at(bytes, at).filter(|tag| !tag.class && tag.index != 0)?;
    Some((tag.index, tag.end))
}

/// Where the class tag or back-reference at `at` ends.
pub(crate) fn tag_end(bytes: &[u8], at: usize) -> usize {
    let len = if View::u16_le_at(bytes, at) == Some(LONG_TAG_WORD) {
        LONG_TAG_LEN
    } else {
        TAG_LEN
    };
    at.checked_add(len).unwrap_or(at)
}

/// The bytes of a class tag that names map index `index`.
pub(crate) fn class_tag_bytes(index: u32) -> Vec<u8> {
    tag_bytes(index, CLASS_TAG_BIT, LONG_CLASS_TAG_BIT)
}

/// The bytes of a back-reference that names map index `index`.
pub(crate) fn back_ref_bytes(index: u32) -> Vec<u8> {
    tag_bytes(index, 0, 0)
}

fn tag_bytes(index: u32, short_bit: u16, long_bit: u32) -> Vec<u8> {
    match u16::try_from(index) {
        Ok(short) if short < LONG_TAG_WORD => (short_bit | short).to_le_bytes().to_vec(),
        _ => {
            let mut bytes = LONG_TAG_WORD.to_le_bytes().to_vec();
            bytes.extend((long_bit | index).to_le_bytes());
            bytes
        }
    }
}

/// Whether `word` is a class tag in its short form: bit 15 set, and not the word that opens a declaration.
pub(crate) fn is_class_token(word: u16) -> bool {
    word & CLASS_TAG_BIT != 0 && word != u16::MAX
}

/// The map index of the short class tag `word`, for a place whose layout holds one u16.
pub(crate) fn short_class_index(word: u16) -> Option<u16> {
    is_class_token(word).then_some(word & !CLASS_TAG_BIT)
}

/// Whether `w` can open an object: the first word of a declaration, of a class tag or of its long form.
pub(crate) fn tagword(w: u16) -> bool {
    w == LONG_TAG_WORD || w & CLASS_TAG_BIT != 0
}

pub(crate) fn is_id_rep_class(class: &str) -> bool {
    class.ends_with("IdRep_c") || class.ends_with("IdRep2_c")
}

pub(crate) fn is_surf_id_rep_class(class: &str) -> bool {
    class.ends_with("SurfIdRep_c") || class.ends_with("SurfIdRep2_c")
}

/// The number of own u32 words that a non-wrapping `*IdRep_c` class writes
/// (`docs/formats/sldprt.md` §2.3).
pub(crate) fn identity_own_words(class: &str) -> Option<usize> {
    Some(match class {
        "moSimpleSurfIdRep_c"
        | "moDraftSurfIdRep_c"
        | "moFromSktEntSurfIdRep_c"
        | "moFromSktTopSurfIdRep_c"
        | "moFilletSurfIdRep_c"
        | "moThinOffsetSurfIdRep_c"
        | "moWireEdgeIdRep_c"
        | "moSimpleEdgeIdRep_c"
        | "moEndEdgeIdRep_c"
        | "moBottomEdgeIdRep_c"
        | "moTopEdgeIdRep_c"
        | "moStartEdgeIdRep_c"
        | "moSegmEdgeIdRep_c"
        | "moSimpleCoreSurfIdRep_c"
        | "moSimpleCavitySurfIdRep_c"
        | "moFaceBlendSurfIdRep_c" => 1,
        "moMoldPartingGeomSurfIdRep_c"
        | "moMoldPartingGeomEdgeIdRep_c"
        | "moMoldPartingGeomStartEdgeIdRep_c"
        | "moMoldPartingGeomEndEdgeIdRep_c"
        | "moEndFaceSurfIdRep_c"
        | "moFormFeatureSurfIdRep_c"
        | "moThinClosingSurfIdRep_c"
        | "moUnBendSurfIdRep_c"
        | "moBendEndSurfIdRep_c"
        | "moRadiateSurfIdRep_c"
        | "moSegmLeftTrimEdgeIdRep_c"
        | "moSegmRightTrimEdgeIdRep_c"
        | "moSweepSideSurfIdRep_c"
        | "moRadiateEdgeIdRep_c"
        | "moWzdHoleSurfIdRep_c"
        | "moTrimWireExtEdgeIdRep_c"
        | "moNetSideSurfIdRep_c" => 2,
        "moCornerRelief3IntSurfIdRep_c"
        | "moFromSktEnt3IntSurfIdRep_c"
        | "moEndFace3IntSurfIdRep_c"
        | "moSideFace3IntSurfIdRep_c"
        | "moPenetratedFace3IntSurfIdRep_c"
        | "moExtensionSurfIdRep_c"
        | "moMacroFeatEdgeIdRep_c" => {
            const WORDS: usize = crate::layout::three_int_identity_own::LEN / 4;
            WORDS
        }
        "moSurfaceIdRep_c" => 0,
        _ => return None,
    })
}

/// `(lane_words, list_words)` for wrapping `*IdRep_c` / `*IdRep2_c` classes
/// (`docs/formats/sldprt.md` §2.3, §5).
pub(crate) fn wrapper_identity_words(class: &str) -> Option<(usize, usize)> {
    Some(match class {
        "moDerivedSurfIdRep_c"
        | "moDerivedEdgeIdRep_c"
        | "moLeftTrimEdgeIdRep_c"
        | "moRightTrimEdgeIdRep_c"
        | "moTrimExtEdgeIdRep_c"
        | "moSurfExtNeighborIdRep_c"
        | "moMoldPartingLineSurfIdRep_c"
        | "moPLineProjIdRep_c"
        | "moPLineSurfIdRep_c"
        | "moPunchSurfIdRep_c"
        | "moMirPatternSurfIdRep2_c"
        | "moCopySurfIdRep_c"
        | "moIndirectSurfIdRep2_c" => (1, 1),
        "moDerivedSurfIdRep2_c" | "moCirPatternSurfIdRep_c" => (2, 1),
        "moLPatternSurfIdRep_c"
        | "moCirPatternSurfIdRep2_c"
        | "moSurfExtTrimmedEdgeIdRep_c"
        | "moPttnBodyEdgeIdRep_c"
        | "moLeftSculptEdgeIdRep_c"
        | "moRightSculptEdgeIdRep_c"
        | "moPLineInterSurfIdRep_c" => (2, 2),
        "moMacroFeatRefSurfIdRep_c" => (3, 3),
        "moMirPatternSurfIdRep_c" | "moIndirectSurfIdRep_c" | "moShellSurfIdRep_c" => (0, 0),
        _ => return None,
    })
}

/// Whether `bytes[at..at + len]` lies in bounds and is all zero.
pub(crate) fn zeros_at(bytes: &[u8], at: usize, len: usize) -> bool {
    at.checked_add(len)
        .and_then(|end| bytes.get(at..end))
        .is_some_and(|slice| slice.iter().all(|&byte| byte == 0))
}

/// Every offset in `range` where `needle` starts (overlapping) and `keep` accepts.
pub(crate) fn matching_offsets<'a>(
    payload: &'a [u8],
    needle: &[u8],
    range: std::ops::Range<usize>,
    mut keep: impl FnMut(usize) -> bool + 'a,
) -> impl Iterator<Item = usize> + 'a {
    let finder = memchr::memmem::Finder::new(needle).into_owned();
    let mut from = range.start;
    let end = range.end.min(payload.len());
    let search_end = needle
        .len()
        .checked_sub(1)
        .and_then(|tail| end.checked_add(tail))
        .map_or(payload.len(), |next| next.min(payload.len()));
    std::iter::from_fn(move || loop {
        if from >= end {
            return None;
        }
        let rest = payload.get(from..search_end)?;
        let at = from.checked_add(finder.find(rest)?)?;
        if at >= end {
            return None;
        }
        from = at.checked_add(1)?;
        if keep(at) {
            return Some(at);
        }
    })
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
    } else if at
        .checked_add(STRING_MARKER.len())
        .and_then(|end| payload.get(at..end))
        == Some(&STRING_MARKER[..])
    {
        Word::String
    } else if class_tag_at(payload, at).is_some() {
        Word::Tag
    } else if word < DATA_WORD_FLOOR {
        Word::Small
    } else {
        Word::Data
    }
}

#[cfg(test)]
mod tests {
    use super::{back_ref_at, back_ref_bytes, class_tag_at, class_tag_bytes, tag_end};

    #[test]
    fn a_tag_and_a_reference_give_back_their_index() {
        for (index, len) in [(1, 2), (0x7ffe, 2), (0x7fff, 6), (0x1_0000, 6)] {
            let tag = class_tag_bytes(index);
            assert_eq!(class_tag_at(&tag, 0), Some((index, len)));
            assert_eq!(back_ref_at(&tag, 0), None);
            assert_eq!(tag_end(&tag, 0), len);
            let reference = back_ref_bytes(index);
            assert_eq!(back_ref_at(&reference, 0), Some((index, len)));
            assert_eq!(class_tag_at(&reference, 0), None);
            assert_eq!(tag_end(&reference, 0), len);
        }
    }

    #[test]
    fn a_declaration_and_a_null_pointer_are_neither() {
        for word in [[0xff, 0xff], [0, 0]] {
            assert_eq!(class_tag_at(&word, 0), None);
            assert_eq!(back_ref_at(&word, 0), None);
        }
    }
}
