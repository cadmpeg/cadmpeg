// SPDX-License-Identifier: Apache-2.0
//! The confirmation of a feature block's tail end from the class's own bytes (§2.3).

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
    match class {
        "moProfileFeature_c" | "mo3DProfileFeature_c" => {
            reader.zeros(at, profile_own::LEN) && objat(reader, at + profile_own::LEN)
        }
        "moRefPlane_c" => {
            reader.zeros(at, ref_plane_body::ONE_34)
                && reader
                    .pu32(at + ref_plane_body::ONE_34)
                    .is_ok_and(|one| one == 1)
                && reader.zeros(
                    at + ref_plane_body::ZERO_38,
                    ref_plane_body::ONE_54 - ref_plane_body::ZERO_38,
                )
                && reader
                    .pu32(at + ref_plane_body::ONE_54)
                    .is_ok_and(|one| one == 1)
        }
        "moExtrusion_c" | "moHoleWzd_c" | "moLPattern_c" | "moMirrorPattern_c" => {
            body_head_at(reader, class, at)
        }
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
    (reader.pu32(at).ok()? == folder_own::WORD_VALUE).then_some(at + folder_own::LEN)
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
        body_folder_form(reader, own).map(|length| own - at + length)
    })
}

/// The length of the zero bytes and the object of a body folder at `at` (§2.3).
fn body_folder_form(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let lead = folder_zeros(reader);
    if !reader.zeros(at, lead) {
        return None;
    }
    let after = at + lead;
    let tail = if objat(reader, after) {
        0
    } else if reader.zeros(after, 4) && objat(reader, after + 4) {
        4
    } else if reader
        .pu16(after)
        .is_ok_and(|index| index < 0x8000 && objat(reader, after + 2))
    {
        2
    } else {
        return None;
    };
    Some(lead + tail)
}

/// The own-bytes record of a favourite folder at `at`: u32 `0` and u32 `1`, or a u16 count from
/// `0` and the object that follows it, and from [`FOLDER_OWN_WORD_VERSION`] the folder's u32 `0`
/// before them (§2.3).
fn favourite_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    favourite_folder_form(reader, at).or_else(|| {
        let own = after_written_folder_word(reader, at)?;
        favourite_folder_form(reader, own).map(|length| own - at + length)
    })
}

/// The length of a favourite folder's two words or of its empty count and first item at `at`
/// (§2.3).
fn favourite_folder_form(reader: &Reader<'_>, at: usize) -> Option<usize> {
    const TWO_WORDS: usize = 8;
    const EMPTY_COUNT: usize = 2;
    if reader.pu32(at).is_ok_and(|word| word == 0) && reader.pu32(at + 4).is_ok_and(|one| one == 1)
    {
        return Some(TWO_WORDS);
    }
    (reader.pu16(at).is_ok_and(|count| count == 0) && objat(reader, at + 2)).then_some(EMPTY_COUNT)
}

/// The own-bytes record of a history folder at `at`: the folder's u32 `0` from
/// [`FOLDER_OWN_WORD_VERSION`] and a u16 count of history items, then the first item (§2.3).
fn history_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    const COUNT: usize = 2;
    let own = after_folder_own_word(reader, at)?;
    (reader.pu16(own).is_ok() && objat(reader, own + COUNT)).then_some(own - at + COUNT)
}

/// The own-bytes record of a folder that writes no bytes of its own before the next object: the
/// folder's u32 `0` of a file from [`FOLDER_OWN_WORD_VERSION`] at `at` (§2.3).
fn folder_word_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_written_folder_word(reader, at)?;
    objat(reader, own).then_some(own - at)
}

/// The own-bytes record of a selection-set folder at `at`: u16 `0` and u32 `1`, then the next
/// object, and from [`FOLDER_OWN_WORD_VERSION`] the folder's u32 `0` before them (§2.3).
fn selection_set_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_folder_own_word(reader, at)?;
    (reader
        .pu16(own + selection::COUNT)
        .is_ok_and(|count| count == selection::COUNT_VALUE)
        && reader
            .pu32(own + selection::ONE)
            .is_ok_and(|one| one == selection::ONE_VALUE)
        && objat(reader, own + selection::LEN))
    .then_some(own - at + selection::LEN)
}

/// The own-bytes record of a material folder at `at`: the folder's u32 `0` from
/// [`FOLDER_OWN_WORD_VERSION`], a `CString`, a u32 and the object that follows (§2.3). A file
/// below [`MATERIAL_FOLDER_WORD_VERSION`] writes no u32, so the object follows the `CString`.
fn material_folder_record(reader: &Reader<'_>, at: usize) -> Option<usize> {
    let own = after_folder_own_word(reader, at)?;
    let length = cstring_at(reader, own)?;
    let after = own + length;
    let tail = if reader.pu32(after).is_ok() && objat(reader, after + 4) {
        4
    } else if ver_or(reader, u32::MAX) < MATERIAL_FOLDER_WORD_VERSION && objat(reader, after) {
        0
    } else {
        return None;
    };
    Some(after + tail - at)
}

/// The length of the `CString` at `at`: `ff fe ff`, its count and two bytes for each unit (§2.2).
fn cstring_at(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if !reader.eq(at, &[0xff, 0xfe, 0xff]) {
        return None;
    }
    let count = usize::from(reader.byte(at + 3).ok()?);
    let (count, head) = if count == 0xff {
        (usize::from(reader.pu16(at + 4).ok()?), 6)
    } else {
        (count, 4)
    };
    let length = head + 2 * count;
    (at + length <= reader.len()).then_some(length)
}

/// Whether the feature body head of `class` parses at `at` (§2.3). The reader keeps its position,
/// its object map and its counters.
fn body_head_at(reader: &mut Reader<'_>, class: &str, at: usize) -> bool {
    let snapshot = reader.snapshot();
    reader.p = at;
    let parsed = bodyhead(reader, class).is_ok();
    reader.restore(snapshot);
    parsed
}

/// Whether a cosmetic thread's block end is followed by the u16 `0` of [`THREAD_FRAME_LEAD`] and
/// the first object of the thread's frame (§2.3). Below [`THREAD_FRAME_ANY_CLASS_VERSION`] that
/// object is a `moCompEdge_c` edge; from it, a frame object of any class the file declares.
fn thread_frame_tail(reader: &Reader<'_>, at: usize) -> bool {
    if !reader.zeros(at, THREAD_FRAME_LEAD) {
        return false;
    }
    let frame = at + THREAD_FRAME_LEAD;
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
    if !reader.zeros(at, own::IDENTITY_COUNT) {
        return false;
    }
    let Some(count) = reader.pu16(at + own::IDENTITY_COUNT).ok() else {
        return false;
    };
    if !reader.zeros(at + own::COUNT_GAP, own::KIND - own::COUNT_GAP)
        || !reader
            .pu32(at + own::KIND)
            .is_ok_and(|kind| kind == FILLET_KIND)
        || !reader.zeros(at + own::KIND_GAP, own::ONE_34 - own::KIND_GAP)
        || !reader
            .pu32(at + own::ONE_34)
            .is_ok_and(|one| one == own::ONE_34_VALUE)
        || !reader.zeros(at + own::ONE_GAP, own::ONE_54 - own::ONE_GAP)
        || !reader
            .pu32(at + own::ONE_54)
            .is_ok_and(|one| one == own::ONE_54_VALUE)
    {
        return false;
    }
    let rest = at + own::LEN + if count == 0 { 0 } else { 4 };
    if !reader
        .pu16(rest + rest_table::COUNT)
        .is_ok_and(|count| count == rest_table::COUNT_VALUE)
        || reader.pu32(rest + rest_table::WORD).is_err()
        || !reader
            .pu32(rest + rest_table::FLAG)
            .is_ok_and(|flag| flag <= FILLET_FLAG_MAX)
        || reader.pu32(rest + rest_table::VALUE).is_err()
        || !reader.zeros(
            rest + rest_table::GAP,
            rest_table::WORD_30 - rest_table::GAP,
        )
        || reader.pu32(rest + rest_table::WORD_30).is_err()
        || !reader.zeros(
            rest + rest_table::GAP_30,
            rest_table::LAST - rest_table::GAP_30,
        )
        || reader.pu32(rest + rest_table::LAST).is_err()
    {
        return false;
    }
    objat(reader, rest + rest_table::LEN)
}
