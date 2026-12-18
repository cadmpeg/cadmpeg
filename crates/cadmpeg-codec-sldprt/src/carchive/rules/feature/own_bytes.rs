// SPDX-License-Identifier: Apache-2.0
//! The confirmation of a feature block's tail end from the class's own bytes (§2.3).

use super::{before_named_string, bodyhead, objat, ver_or, THREAD_FRAME_LEAD};
use crate::carchive::reader::Reader;
use crate::layout::folder_block_own_word as folder_own;

/// The ten zero bytes a sketch feature writes after its block, before its `sgSketch` object
/// (§2.3).
const PROFILE_OWN_LEAD: usize = 10;

/// The reference plane's own bytes after its block: 34 zero bytes, then u32 `1` (§2.3).
const REF_PLANE_OWN_LEAD: usize = 34;

/// The sixteen zero bytes of a reference plane's own bytes after that u32 `1`.
const REF_PLANE_OWN_GAP: usize = 16;

/// The second u32 `1` of a reference plane's own bytes.
const REF_PLANE_OWN_SECOND: usize = 54;

/// The ten zero bytes a body folder writes after its block below `swVersion` 10000, and the
/// twelve it writes from it (§2.3).
const BODY_FOLDER_OWN_LEAD: usize = 10;
const BODY_FOLDER_OWN_LEAD_LATER: usize = 12;

/// The `swVersion` from which a folder class writes u32 `0` after its block tail, before its own
/// bytes (§2.3).
const FOLDER_OWN_WORD_VERSION: u32 = 11000;

/// Whether the bytes after a feature block confirm that its tail ends at `at`: the class's own
/// bytes stand there and the object after them opens (§2.3).
pub(super) fn own_tail_at(reader: &mut Reader<'_>, class: &str, at: usize) -> bool {
    match class {
        "moProfileFeature_c" | "mo3DProfileFeature_c" => {
            reader.zeros(at, PROFILE_OWN_LEAD) && objat(reader, at + PROFILE_OWN_LEAD)
        }
        "moRefPlane_c" => {
            reader.zeros(at, REF_PLANE_OWN_LEAD)
                && reader
                    .pu32(at + REF_PLANE_OWN_LEAD)
                    .is_ok_and(|one| one == 1)
                && reader.zeros(at + REF_PLANE_OWN_LEAD + 4, REF_PLANE_OWN_GAP)
                && reader
                    .pu32(at + REF_PLANE_OWN_SECOND)
                    .is_ok_and(|one| one == 1)
        }
        "moSolidBodyFolder_c"
        | "moSurfaceBodyFolder_c"
        | "moFeatSolidBodyFolder_c"
        | "moFeatSurfaceBodyFolder_c" => body_folder_tail(reader, at),
        "moExtrusion_c" | "moHoleWzd_c" | "moLPattern_c" | "moMirrorPattern_c" => {
            body_head_at(reader, class, at)
        }
        "moMaterialFolder_c" => material_folder_tail(reader, at),
        "moFavoriteFolder_c" => favourite_folder_tail(reader, at),
        "moHistoryFolder_c" => history_folder_tail(reader, at),
        "moDocsFolder_c"
        | "moCommentsFolder_c"
        | "moEqnFolder_c"
        | "moSensorFolder_c"
        | "moNotesAreaFtrFolder_c" => folder_word_then_object(reader, at),
        "moSelectionSetFolder_c" => selection_set_folder_tail(reader, at),
        "Fillet_c" => fillet_tail(reader, at),
        _ if super::COSMETIC_THREADS.contains(&class) => thread_frame_tail(reader, at),
        _ => false,
    }
}

/// Whether a body folder's own bytes stand at `at`: ten zero bytes below `swVersion` 10000 and
/// twelve from it, then a reference to an object already written, u32 `0`, or the object itself
/// (§2.3).
fn body_folder_tail(reader: &Reader<'_>, at: usize) -> bool {
    let lead = if before_named_string(reader) {
        BODY_FOLDER_OWN_LEAD
    } else {
        BODY_FOLDER_OWN_LEAD_LATER
    };
    if !reader.zeros(at, lead) {
        return false;
    }
    let at = at + lead;
    objat(reader, at)
        || (reader.zeros(at, 4) && objat(reader, at + 4))
        || reader
            .pu16(at)
            .is_ok_and(|index| index < 0x8000 && objat(reader, at + 2))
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

/// The offset of the own bytes of the folder whose block tail ends at `at`, after the u32 `0`
/// that a file from [`FOLDER_OWN_WORD_VERSION`] writes there (§2.3).
fn after_folder_own_word(reader: &Reader<'_>, at: usize) -> Option<usize> {
    if ver_or(reader, u32::MAX) < FOLDER_OWN_WORD_VERSION {
        return Some(at);
    }
    (reader.pu32(at).ok()? == folder_own::WORD_VALUE).then_some(at + folder_own::LEN)
}

/// Whether a folder without own bytes writes its u32 `0` at `at` and then the next object (§2.3).
fn folder_word_then_object(reader: &Reader<'_>, at: usize) -> bool {
    after_folder_own_word(reader, at).is_some_and(|own| own != at && objat(reader, own))
}

/// Whether a material folder's own bytes stand at `at`: the folder's u32 `0`, a `CString`, a u32
/// and the object that follows (§2.3).
fn material_folder_tail(reader: &Reader<'_>, at: usize) -> bool {
    let Some(own) = after_folder_own_word(reader, at) else {
        return false;
    };
    let Some(length) = cstring_at(reader, own) else {
        return false;
    };
    let after = own + length;
    reader.pu32(after).is_ok() && objat(reader, after + 4)
}

/// Whether a favourite folder's own bytes stand at `at`: u32 `0` and u32 `1`, or a u16 count from
/// `0` and the object that follows it (§2.3).
fn favourite_folder_tail(reader: &Reader<'_>, at: usize) -> bool {
    (reader.pu32(at).is_ok_and(|word| word == 0) && reader.pu32(at + 4).is_ok_and(|one| one == 1))
        || (reader.pu16(at).is_ok_and(|count| count == 0) && objat(reader, at + 2))
}

/// Whether a history folder's own bytes stand at `at`: the folder's u32 `0` and a u16 count of
/// history items, then the first item (§2.3).
fn history_folder_tail(reader: &Reader<'_>, at: usize) -> bool {
    let Some(own) = after_folder_own_word(reader, at) else {
        return false;
    };
    reader.pu16(own).is_ok() && objat(reader, own + 2)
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

/// The u16 `0` that opens a selection-set folder's own bytes (§2.3).
const SELECTION_FOLDER_OWN_COUNT: u16 = 0;

/// The u32 `1` of a selection-set folder's own bytes (§2.3).
const SELECTION_FOLDER_OWN_ONE: u32 = 1;

/// The length of a selection-set folder's own bytes: u16 `0` and u32 `1` (§2.3).
const SELECTION_FOLDER_OWN_LEN: usize = 6;

/// Whether a selection-set folder's own bytes stand at `at`: u16 `0` and u32 `1`, then the next
/// object; from `swVersion` 11000 the folder's u32 `0` precedes them (§2.3).
fn selection_set_folder_tail(reader: &Reader<'_>, at: usize) -> bool {
    let Some(own) = after_folder_own_word(reader, at) else {
        return false;
    };
    reader
        .pu16(own)
        .is_ok_and(|count| count == SELECTION_FOLDER_OWN_COUNT)
        && reader
            .pu32(own + 2)
            .is_ok_and(|one| one == SELECTION_FOLDER_OWN_ONE)
        && objat(reader, own + SELECTION_FOLDER_OWN_LEN)
}

/// Whether a cosmetic thread's block end is followed by the u16 `0` of [`THREAD_FRAME_LEAD`] and
/// the first object of the thread's frame (§2.3). The object is a `moCompEdge_c` edge below
/// `swVersion` 11000 and a frame object of any class from it.
fn thread_frame_tail(reader: &Reader<'_>, at: usize) -> bool {
    reader.zeros(at, THREAD_FRAME_LEAD) && objat(reader, at + THREAD_FRAME_LEAD)
}

/// The fourteen zero bytes that open a fillet's own bytes (§2.3).
const FILLET_OWN_LEAD: usize = 14;
/// The fillet's count *k* of surface identity objects in its own bytes (§2.3).
const FILLET_OWN_COUNT: usize = 14;
/// The four zero bytes between *k* and the fillet's kind word (§2.3).
const FILLET_OWN_COUNT_GAP: usize = 4;
/// The u32 `3` that names a fillet in its own bytes; a chamfer writes `0` there (§2.3).
const FILLET_OWN_KIND: usize = 20;
const FILLET_OWN_KIND_VALUE: u32 = 3;
/// The ten zero bytes between the kind word and the first u32 `1` (§2.3).
const FILLET_OWN_KIND_GAP: usize = 10;
const FILLET_OWN_ONE: usize = 34;
const FILLET_OWN_ONE_GAP: usize = 16;
const FILLET_OWN_SECOND_ONE: usize = 54;
/// The u32 that follows the +54 u32 only when *k* is not zero (§2.3).
const FILLET_OWN_WORD: usize = 58;

/// The second table of a fillet's own bytes, at offsets from its first field (§2.3): u16 `0`, a
/// u32, a u32 of `0` or `1`, a u32, sixteen zero bytes, a u32, thirty zero bytes and a u32, which
/// ends 68 bytes after the first field.
const FILLET_REST_COUNT: u16 = 0;
const FILLET_REST_WORD: usize = 2;
const FILLET_REST_FLAG: usize = 6;
const FILLET_REST_FLAG_MAX: u32 = 1;
const FILLET_REST_VALUE: usize = 10;
const FILLET_REST_GAP: usize = 14;
const FILLET_REST_GAP_LEN: usize = 16;
const FILLET_REST_TAIL_WORD: usize = 30;
const FILLET_REST_TAIL_GAP: usize = 34;
const FILLET_REST_TAIL_GAP_LEN: usize = 30;
const FILLET_REST_LAST: usize = 64;
/// The length of the second table: the object's bytes end at +68 of it (§2.3).
const FILLET_REST_LEN: usize = 68;

/// Whether a fillet's own bytes stand at `at` and end there at the next object (§2.3). The record
/// is fixed except for the u32 that a nonzero *k* adds, so its end places the end of the block:
/// the next object opens 68 bytes after the second table's first field.
fn fillet_tail(reader: &Reader<'_>, at: usize) -> bool {
    if !reader.zeros(at, FILLET_OWN_LEAD) {
        return false;
    }
    let Some(count) = reader.pu16(at + FILLET_OWN_COUNT).ok() else {
        return false;
    };
    if !reader.zeros(at + FILLET_OWN_COUNT + 2, FILLET_OWN_COUNT_GAP)
        || !reader
            .pu32(at + FILLET_OWN_KIND)
            .is_ok_and(|kind| kind == FILLET_OWN_KIND_VALUE)
        || !reader.zeros(at + FILLET_OWN_KIND + 4, FILLET_OWN_KIND_GAP)
        || !reader.pu32(at + FILLET_OWN_ONE).is_ok_and(|one| one == 1)
        || !reader.zeros(at + FILLET_OWN_ONE + 4, FILLET_OWN_ONE_GAP)
        || !reader
            .pu32(at + FILLET_OWN_SECOND_ONE)
            .is_ok_and(|one| one == 1)
    {
        return false;
    }
    let rest = at + FILLET_OWN_WORD + if count == 0 { 0 } else { 4 };
    if !reader
        .pu16(rest)
        .is_ok_and(|count| count == FILLET_REST_COUNT)
        || reader.pu32(rest + FILLET_REST_WORD).is_err()
        || !reader
            .pu32(rest + FILLET_REST_FLAG)
            .is_ok_and(|flag| flag <= FILLET_REST_FLAG_MAX)
        || reader.pu32(rest + FILLET_REST_VALUE).is_err()
        || !reader.zeros(rest + FILLET_REST_GAP, FILLET_REST_GAP_LEN)
        || reader.pu32(rest + FILLET_REST_TAIL_WORD).is_err()
        || !reader.zeros(rest + FILLET_REST_TAIL_GAP, FILLET_REST_TAIL_GAP_LEN)
        || reader.pu32(rest + FILLET_REST_LAST).is_err()
    {
        return false;
    }
    objat(reader, rest + FILLET_REST_LEN)
}
