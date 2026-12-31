// SPDX-License-Identifier: Apache-2.0
//! The confirmation of a feature block's tail end from the class's own bytes (§2.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{bodyhead, folder_zeros, isclass, objat, ver_or, THREAD_FRAME_LEAD};
use crate::carchive::reader::Reader;
use crate::layout::{
    fillet_own_bytes as own, fillet_own_tail as rest_table, folder_block_own_word as folder_own,
    ref_plane_body, selection_set_folder_own_bytes as selection,
    sketch_feature_own_zeros as profile_own,
};

/// The `swVersion` from which a folder class writes u32 `0` after its block tail, before its own
/// bytes (§2.3).
const FOLDER_OWN_WORD_VERSION: u32 = 11000;

/// The `swVersion` from which the first object of a cosmetic thread's frame is of any class the
/// file declares; below it that object is a `moCompEdge_c` edge (§2.3).
const THREAD_FRAME_ANY_CLASS_VERSION: u32 = 11000;

/// The first `swVersion` whose material folder writes a u32 after its `CString` (§2.3).
const MATERIAL_FOLDER_WORD_VERSION: u32 = 8000;

/// Whether the bytes after a feature block confirm that its tail ends at `at`: the class's own
/// bytes stand there and the object after them opens (§2.3).
pub(super) fn own_tail_at(reader: &mut Reader<'_>, class: &str, at: usize) -> bool {
    folder_record(reader, class, at).is_some() || own_bytes_at(reader, class, at)
}

/// Whether the class's own bytes stand at the end of the save version's tail, `kind` + `end`, and
/// reach `at`, where an object opens: the end confirms `at` (§2.3).
pub(super) fn own_tail_spans_save_end(
    reader: &Reader<'_>,
    class: &str,
    kind: usize,
    end: usize,
    at: usize,
) -> bool {
    let Some(start) = kind.checked_add(end) else {
        return false;
    };
    let Some(gap) = at.checked_sub(start).filter(|&gap| gap > 0) else {
        return false;
    };
    folder_record(reader, class, start) == Some(gap) && objat(reader, at)
}

/// Whether the bytes of the classes that write no counted record stand at `at`: the own bytes of
/// a sketch feature, a reference plane, a feature body, a fillet or a cosmetic thread (§2.3).
fn own_bytes_at(reader: &mut Reader<'_>, class: &str, at: usize) -> bool {
    const REF_PLANE_ZERO_LEN: usize = ref_plane_body::ONE_54 - ref_plane_body::ZERO_38;
    match class {
        "moProfileFeature_c" | "mo3DProfileFeature_c" => {
            reader.zeros(at, profile_own::LEN)
                && at
                    .checked_add(profile_own::LEN)
                    .is_some_and(|next| objat(reader, next))
        }
        "moRefPlane_c" | "moCoordSys_c" => {
            let Some(one_34) = at.checked_add(ref_plane_body::ONE_34) else {
                return false;
            };
            let Some(zero_38) = at.checked_add(ref_plane_body::ZERO_38) else {
                return false;
            };
            let Some(one_54) = at.checked_add(ref_plane_body::ONE_54) else {
                return false;
            };
            reader.zeros(at, ref_plane_body::ONE_34)
                && reader.pu32(one_34).is_ok_and(|one| one == 1)
                && reader.zeros(zero_38, REF_PLANE_ZERO_LEN)
                && reader.pu32(one_54).is_ok_and(|one| one == 1)
        }
        "moExtrusion_c" | "moHoleWzd_c" | "moLPattern_c" | "moMirrorPattern_c"
        | "moTablePattern_c" => body_head_at(reader, class, at),
        "Fillet_c" => fillet_tail(reader, at),
        _ if super::COSMETIC_THREADS.contains(&class) => thread_frame_tail(reader, at),
        _ => false,
    }
}

/// The length of the own-bytes record of a folder class at `at`, where the object that the record
/// ends at opens, or `None` where those bytes are no record of that class (§2.3). The record
/// includes the u32 `0` that a file from [`FOLDER_OWN_WORD_VERSION`] writes at the end of the tail.
fn folder_record(reader: &Reader<'_>, class: &str, at: usize) -> Option<usize> {
    match class {
        "moMaterialFolder_c" => material_folder_record(reader, at),
        "moFavoriteFolder_c" => favourite_folder_record(reader, at),
        "moHistoryFolder_c" => history_folder_record(reader, at),
        "moDocsFolder_c"
        | "moCommentsFolder_c"
        | "moEqnFolder_c"
        | "moSensorFolder_c"
        | "moNotesAreaFtrFolder_c"
        | "moConfigTableFolder_c"
        | "moRefAxisFtrFolder_c"
        | "moMateReferenceGroupFolder_c"
        | "moFoldUpDownSketchFolder_c" => folder_word_record(reader, at),
        "moSelectionSetFolder_c" => selection_set_folder_record(reader, at),
        "moSolidBodyFolder_c"
        | "moSurfaceBodyFolder_c"
        | "moFeatSolidBodyFolder_c"
        | "moFeatSurfaceBodyFolder_c" => body_folder_record(reader, at),
        _ => None,
    }
}

/// The offset of the own bytes of the folder whose block tail ends at `at`, after the u32 `0`
/// that a file from [`FOLDER_OWN_WORD_VERSION`] writes there (§2.3).
fn after_folder_own_word(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if ver_or(reader, u32::MAX) < FOLDER_OWN_WORD_VERSION {
        return Some(at);
    }
    (reader.pu32(at).ok()? == folder_own::WORD_VALUE)
        .then(|| at.checked_add(folder_own::LEN))
        .flatten()
}

/// The offset of the own bytes of a folder that a file from [`FOLDER_OWN_WORD_VERSION`] writes
/// the u32 `0` of, where that word stands at `at` (§2.3).
fn after_written_folder_word(reader: &Reader<'_>, at: usize) -> Option<usize> {
    after_folder_own_word(reader, at).filter(|&own| own != at)
}

/// The own-bytes record of a body folder at `at`: the ten zero bytes of a file below `swVersion`
/// 10000 or the twelve of a later file, then a reference to an object already written, u32 `0`
/// or the object itself, and from [`FOLDER_OWN_WORD_VERSION`] the folder's u32 `0` before them
/// (§2.3).
fn body_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    body_folder_form(reader, at).or_else(|| {
        let own = after_written_folder_word(reader, at)?;
        let length = body_folder_form(reader, own)?;
        own.checked_sub(at)?.checked_add(length)
    })
}

/// The length of the zero bytes and the object of a body folder at `at` (§2.3).
fn body_folder_form(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let lead = folder_zeros(reader);
    if !reader.zeros(at, lead) {
        return None;
    }
    let after = at.checked_add(lead)?;
    let tail = if objat(reader, after) {
        0
    } else if reader.zeros(after, 4) && after.checked_add(4).is_some_and(|next| objat(reader, next))
    {
        4
    } else {
        // A null pointer or a back-reference to an earlier object.
        let end = reader.tag_end(after);
        ((reader.zeros(after, 2) || reader.back_ref_at(after).is_some()) && objat(reader, end))
            .then(|| end.checked_sub(after))
            .flatten()?
    };
    lead.checked_add(tail)
}

/// The own-bytes record of a favourite folder at `at`: u32 `0` and u32 `1`, or a u16 count from
/// `0` and the object that follows it, and from [`FOLDER_OWN_WORD_VERSION`] the folder's u32 `0`
/// before them (§2.3).
fn favourite_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    favourite_folder_form(reader, at).or_else(|| {
        let own = after_written_folder_word(reader, at)?;
        let length = favourite_folder_form(reader, own)?;
        own.checked_sub(at)?.checked_add(length)
    })
}

/// The length of a favourite folder's two words or of its empty count and first item at `at`
/// (§2.3).
fn favourite_folder_form(reader: &Reader<'_>, at: usize) -> Option<usize> {
    const TWO_WORDS: usize = 8;
    const EMPTY_COUNT: usize = 2;
    if reader.pu32(at).is_ok_and(|word| word == 0)
        && at
            .checked_add(4)
            .is_some_and(|second| reader.pu32(second).is_ok_and(|one| one == 1))
    {
        return Some(TWO_WORDS);
    }
    (reader.pu16(at).is_ok_and(|count| count == 0)
        && at.checked_add(2).is_some_and(|next| objat(reader, next)))
    .then_some(EMPTY_COUNT)
}

/// The own-bytes record of a history folder at `at`: the folder's u32 `0` from
/// [`FOLDER_OWN_WORD_VERSION`] and a u16 count of history items, then the first item (§2.3).
fn history_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    const COUNT: usize = 2;
    let own = after_folder_own_word(reader, at)?;
    let next = own.checked_add(COUNT)?;
    if reader.pu16(own).is_ok() && objat(reader, next) {
        own.checked_sub(at)?.checked_add(COUNT)
    } else {
        None
    }
}

/// The own-bytes record of a folder that writes no bytes of its own before the next object: the
/// folder's u32 `0` of a file from [`FOLDER_OWN_WORD_VERSION`] at `at` (§2.3).
fn folder_word_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_written_folder_word(reader, at)?;
    if objat(reader, own) {
        own.checked_sub(at)
    } else {
        None
    }
}

/// The own-bytes record of a selection-set folder at `at`: u16 `0` and u32 `1`, then the next
/// object, and from [`FOLDER_OWN_WORD_VERSION`] the folder's u32 `0` before them (§2.3).
fn selection_set_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_folder_own_word(reader, at)?;
    let count_at = own.checked_add(selection::COUNT)?;
    let one_at = own.checked_add(selection::ONE)?;
    let end = own.checked_add(selection::LEN)?;
    if reader
        .pu16(count_at)
        .is_ok_and(|count| count == selection::COUNT_VALUE)
        && reader
            .pu32(one_at)
            .is_ok_and(|one| one == selection::ONE_VALUE)
        && objat(reader, end)
    {
        own.checked_sub(at)?.checked_add(selection::LEN)
    } else {
        None
    }
}

/// The own-bytes record of a material folder at `at`: the folder's u32 `0` from
/// [`FOLDER_OWN_WORD_VERSION`], a `CString`, a u32 and the object that follows (§2.3). A file
/// below [`MATERIAL_FOLDER_WORD_VERSION`] writes no u32, so the object follows the `CString`.
fn material_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_folder_own_word(reader, at)?;
    let after = reader.cstring_end(own)?;
    let tail = if reader.pu32(after).is_ok()
        && after.checked_add(4).is_some_and(|next| objat(reader, next))
    {
        4
    } else if ver_or(reader, u32::MAX) < MATERIAL_FOLDER_WORD_VERSION && objat(reader, after) {
        0
    } else {
        return None;
    };
    after.checked_add(tail)?.checked_sub(at)
}

/// Whether the feature body head of `class` parses at `at` (§2.3). The reader keeps its position,
/// its object map and its counters.
fn body_head_at(reader: &mut Reader<'_>, class: &str, at: usize) -> bool {
    reader.look_ahead(|reader| {
        reader.p = at;
        bodyhead(reader, class).is_ok()
    })
}

/// Whether a cosmetic thread's block end is followed by the u16 `0` of [`THREAD_FRAME_LEAD`] and
/// the first object of the thread's frame (§2.3). Below [`THREAD_FRAME_ANY_CLASS_VERSION`] that
/// object is a `moCompEdge_c` edge; from it, a frame object of any class the file declares.
fn thread_frame_tail(reader: &Reader<'_>, at: usize) -> bool {
    if !reader.zeros(at, THREAD_FRAME_LEAD) {
        return false;
    }
    let Some(frame) = at.checked_add(THREAD_FRAME_LEAD) else {
        return false;
    };
    if ver_or(reader, u32::MAX) < THREAD_FRAME_ANY_CLASS_VERSION {
        return isclass(reader, frame, &["moCompEdge_c"]).is_ok_and(|edge| edge);
    }
    objat(reader, frame)
}

/// The u32 `3` that names a fillet in its own bytes; a chamfer writes `0` there (§2.3).
const FILLET_KIND: u32 = 3;
/// The largest u32 that the flag of the second table holds (§2.3).
const FILLET_FLAG_MAX: u32 = 1;

/// Whether a fillet's own bytes stand at `at` and end there at the next object (§2.3). The record
/// is fixed except for the u32 that a nonzero *k* adds, so its end places the end of the block:
/// the next object opens 68 bytes after the second table's first field.
fn fillet_tail(reader: &Reader<'_>, at: usize) -> bool {
    const COUNT_GAP_LEN: usize = own::KIND - own::COUNT_GAP;
    const KIND_GAP_LEN: usize = own::ONE_34 - own::KIND_GAP;
    const ONE_GAP_LEN: usize = own::ONE_54 - own::ONE_GAP;
    const REST_GAP_LEN: usize = rest_table::WORD_30 - rest_table::GAP;
    const REST_GAP_30_LEN: usize = rest_table::LAST - rest_table::GAP_30;
    if !reader.zeros(at, own::IDENTITY_COUNT) {
        return false;
    }
    let Some(count_at) = at.checked_add(own::IDENTITY_COUNT) else {
        return false;
    };
    let Some(count) = reader.pu16(count_at).ok() else {
        return false;
    };
    let (
        Some(count_gap_at),
        Some(kind_at),
        Some(kind_gap_at),
        Some(one_34_at),
        Some(one_gap_at),
        Some(one_54_at),
    ) = (
        at.checked_add(own::COUNT_GAP),
        at.checked_add(own::KIND),
        at.checked_add(own::KIND_GAP),
        at.checked_add(own::ONE_34),
        at.checked_add(own::ONE_GAP),
        at.checked_add(own::ONE_54),
    )
    else {
        return false;
    };
    if !reader.zeros(count_gap_at, COUNT_GAP_LEN)
        || !reader.pu32(kind_at).is_ok_and(|kind| kind == FILLET_KIND)
        || !reader.zeros(kind_gap_at, KIND_GAP_LEN)
        || !reader
            .pu32(one_34_at)
            .is_ok_and(|one| one == own::ONE_34_VALUE)
        || !reader.zeros(one_gap_at, ONE_GAP_LEN)
        || !reader
            .pu32(one_54_at)
            .is_ok_and(|one| one == own::ONE_54_VALUE)
    {
        return false;
    }
    let extra: usize = if count == 0 { 0 } else { 4 };
    let Some(rest) = at
        .checked_add(own::LEN)
        .and_then(|rest| rest.checked_add(extra))
    else {
        return false;
    };
    let (
        Some(rest_count_at),
        Some(rest_word_at),
        Some(rest_flag_at),
        Some(rest_value_at),
        Some(rest_gap_at),
        Some(rest_word_30_at),
        Some(rest_gap_30_at),
        Some(rest_last_at),
        Some(end),
    ) = (
        rest.checked_add(rest_table::COUNT),
        rest.checked_add(rest_table::WORD),
        rest.checked_add(rest_table::FLAG),
        rest.checked_add(rest_table::VALUE),
        rest.checked_add(rest_table::GAP),
        rest.checked_add(rest_table::WORD_30),
        rest.checked_add(rest_table::GAP_30),
        rest.checked_add(rest_table::LAST),
        rest.checked_add(rest_table::LEN),
    )
    else {
        return false;
    };
    if !reader
        .pu16(rest_count_at)
        .is_ok_and(|count| count == rest_table::COUNT_VALUE)
        || reader.pu32(rest_word_at).is_err()
        || !reader
            .pu32(rest_flag_at)
            .is_ok_and(|flag| flag <= FILLET_FLAG_MAX)
        || reader.pu32(rest_value_at).is_err()
        || !reader.zeros(rest_gap_at, REST_GAP_LEN)
        || reader.pu32(rest_word_30_at).is_err()
        || !reader.zeros(rest_gap_30_at, REST_GAP_30_LEN)
        || reader.pu32(rest_last_at).is_err()
    {
        return false;
    }
    objat(reader, end)
}

#[cfg(test)]
mod long_reference_tests {
    use super::body_folder_form;
    use crate::test_support::carchive::{declaration, read_with_classes};
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    #[test]
    fn a_body_folder_can_name_an_object_above_the_short_references() {
        let lead = crate::layout::body_folder_own_zeros::LEN;
        let mut bytes = vec![0; lead];
        push_fields(&mut bytes, "ff 7f u32:0x8001");
        bytes.extend(declaration("moBodyFolder_c"));
        let found = read_with_classes(&bytes, HashMap::new(), 0x9000, Some(20_000), |reader| {
            body_folder_form(reader, 0)
        });
        assert_eq!(found, Some(lead + 6));
    }
}
